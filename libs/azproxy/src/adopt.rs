//! Taking a file into the proxy: the part of a look that is the same whether the file came from a drive, from a
//! public link or from `azproxy deploy`.
//!
//! The rules, in the order they are applied:
//!
//! 1. The file is opened: the shape of the zip and its caps, the signature over the exact bytes of `sdt.toml`, the publisher
//!    the signature names against the one that is pinned (by the place file, which for a public link is the `pk` of the link,
//!    or by the first version this proxy took), `min_azproxy` against this program, and the digests of `[files]` against the
//!    entries. A file of the form that the first version of azproxy made is refused with the command that writes it again.
//! 2. The kind of the site: a site of the kind wasix needs the app runner, and this proxy serves static sites, so it is refused
//!    with a sentence that says so.
//! 3. Against the live version: another site id is refused. The same version with the same build id is the same file
//!    again. With `refuse-older` (on by default) an older version is refused, and the same version with other
//!    content is refused too; with it off the proxy serves what it is given as long as the signature is valid.
//! 4. The table of the files must fit the share of memory of one site (`memory-mb` divided among `sites`); a file with more rows
//!    is refused, naming both settings.
//! 5. Every entry is read once and compared with its digest as it is written into `versions/<n>-<root>.partial` (each file is
//!    synced), the marker `complete` is written last, the folder is renamed, and `state/current` is replaced. Until that last
//!    step the old version answers.
//!
//! A site in the mode staged ([`crate::plan`]) stops before the last step: the version is decoded and kept, and a
//! rollout record makes it live. A version that the plan names is not refused for being older than the live one: the
//! owner may go back to it.
//!
//! A refusal is not an error: it is a sentence for `status.txt`, and the live version keeps answering. A failure of
//! the disk is an error.

use std::fs;
use std::path::Path;

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{
    sdtfile::{self, OpenOptions, SdtFile},
    sitemeta::Kind as SiteKind,
    text::unhex,
    FileSource, Kind, SdtError,
};

use crate::{
    limits::Limits,
    plan::{Mode, Plan},
    site::{decode, index_memory, Site, ETAG_BYTES},
    status::{load_publisher, save_publisher, Seen},
    store::{version_name, Store},
    sync::Outcome,
};

/// The bytes of an ETag: the first 16 bytes of a digest, as base64url.

/// Whether the file starts like the form that the first version of azproxy made.
pub(crate) fn first_form(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 8];
    fs::File::open(path).and_then(|mut file| file.read_exact(&mut head)).is_ok() && head == azlin_sdt::prelude::MAGIC
}

/// Everything taking a file needs.
pub struct Adopter<'a> {
    pub store: &'a Store,
    pub limits: &'a Limits,
    /// The publisher the place file pins, if it does.
    pub publisher: Option<[u8; 32]>,
    /// What to call the place in a refusal: "the place", "the link", "the pushed file".
    pub what: &'a str,
    /// Whether what was seen is written to `state/seen.txt` (the look at a place or a link: yes; a pushed file is not
    /// something the next look at the place has seen).
    pub remember: bool,
}

fn io_failure(error: &SdtError) -> Failure {
    Failure::new(exit::IO, "io", error.detail.clone())
}

/// Takes the lock of `state/adopt.lock`: the one who holds it changes `state/current`. The lock ends when the file is dropped.
///
/// # Errors
///
/// An IO failure (74).
pub(crate) fn lock_adoption(store: &Store) -> Result<fs::File, Failure> {
    let path = store.state_dir().join("adopt.lock");
    let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(|error| Failure::io(&path.display().to_string(), &error))?;
    lock.lock().map_err(|error| Failure::io(&path.display().to_string(), &error))?;
    Ok(lock)
}

/// Makes the decoded folder `partial` the version folder `target`. The name of the target holds the version and the root
/// of the file, so a folder that is there already and loads has the same content: it is kept and `partial` is dropped.
/// (A push and the follower of a link that take the same file meet here, and the second must not take the folder away
/// from under the answers that the first one already gives.) A folder that does not load is what a crash left: it is
/// replaced.
fn put_in_place(partial: &Path, target: &Path, limits: &Limits) -> Result<Site, Failure> {
    let io = |path: &Path, error: &std::io::Error| Failure::io(&path.display().to_string(), error);
    if let Ok(site) = Site::load_with(target, Some(limits)) {
        let _ = fs::remove_dir_all(partial);
        return Ok(site);
    }
    if target.exists() {
        fs::remove_dir_all(target).map_err(|error| io(target, &error))?;
    }
    match fs::rename(partial, target) {
        Ok(()) => Site::load_with(target, Some(limits)),
        // Another process put the same folder in place between the look and the rename: take its folder.
        Err(error) => match Site::load_with(target, Some(limits)) {
            Ok(site) => {
                let _ = fs::remove_dir_all(partial);
                Ok(site)
            }
            Err(_) => Err(io(target, &error)),
        },
    }
}

impl Adopter<'_> {
    /// Remembers that `seen` was refused, and says why.
    ///
    /// # Errors
    ///
    /// An IO failure (74) when the note cannot be written.
    pub fn refuse(&self, seen: &Seen, why: String) -> Result<Outcome, Failure> {
        self.remember(seen)?;
        Ok(Outcome::Refused(why))
    }

    fn remember(&self, seen: &Seen) -> Result<(), Failure> {
        if self.remember {
            seen.save(self.store)
        } else {
            Ok(())
        }
    }

    fn refused_by(&self, seen: &Seen, error: &SdtError) -> Result<Outcome, Failure> {
        if matches!(error.kind, Kind::Io) {
            return Err(io_failure(error));
        }
        self.refuse(seen, format!("{} ({})", error.detail, error.code))
    }

    /// Whether the file may replace the live version `live`: `Some` is the answer when it may not (the same file again,
    /// another site, an older version).
    fn compare(&self, file: &SdtFile, live: Option<&Site>, seen: &Seen) -> Result<Option<Outcome>, Failure> {
        let Some(live) = live else { return Ok(None) };
        let Some(generated) = file.meta.generated.as_ref() else { return Ok(None) };
        if unhex::<16>(&generated.site_id) != Some(live.site_id) {
            return self.refuse(seen, format!("the file at {} is another site than the one that is live (its site id differs); this site follows one page", self.what)).map(Some);
        }
        // A version that a signed record of the owner names (a rollout, a preview) is wanted: the rule is for files nobody named.
        let named = Plan::load(self.store)?.names(&file.build_id);
        match generated.version.cmp(&live.version) {
            std::cmp::Ordering::Equal if file.build_id == live.root => {
                self.remember(seen)?;
                Ok(Some(Outcome::Unchanged))
            }
            std::cmp::Ordering::Less if self.limits.refuse_older && !named => self.refuse(seen, format!("the file is version {} and version {} is live: an older version is refused (the setting refuse-older is on)", generated.version, live.version)).map(Some),
            std::cmp::Ordering::Equal if self.limits.refuse_older && !named => self.refuse(seen, format!("the file is version {} like the live one but holds other content: a version number is used once (the setting refuse-older is on)", live.version)).map(Some),
            _ => Ok(None),
        }
    }

    /// The version that `state/current` names now, read again.
    fn live_now(&self) -> Result<Option<Site>, Failure> {
        Ok(match self.store.current()? {
            Some(dir) => Site::load(&dir).ok(),
            None => None,
        })
    }

    /// Opens, checks and decodes the file at `part`, and switches to it when it is allowed.
    ///
    /// The choice and the switch are made under a lock on `state/adopt.lock`, so a push and the follower of a link, two
    /// processes, never switch at the same time, and each decides against the version that is live when it holds the
    /// lock, not the one it saw when it began. The decode, which takes the time, is outside the lock.
    ///
    /// # Errors
    ///
    /// A failure (74) of the disk.
    pub fn adopt(&self, part: &Path, seen: &Seen, current: Option<&Site>) -> Result<Outcome, Failure> {
        let source = FileSource::open(part).map_err(|error| io_failure(&error))?;
        if first_form(part) {
            return self.refuse(seen, format!("the file at {} is of the form that the first version of azproxy made (sealed to a proxy): write it again with azproxy package OLD.sdt NEW.sdt --site HOST (sdt-old-form)", self.what));
        }
        let pinned = match self.publisher {
            Some(key) => Some(key),
            None => load_publisher(self.store)?,
        };
        let options = OpenOptions { limits: self.limits.sdt.clone(), program_version: env!("CARGO_PKG_VERSION").to_string(), publisher: pinned };
        let file = match sdtfile::open(&source, &options) {
            Ok(file) => file,
            Err(error) => return self.refused_by(seen, &error),
        };
        let Some(generated) = file.meta.generated.clone() else {
            return self.refuse(seen, "the file has no tables of azproxy package (sdt-toml-missing)".to_string());
        };
        if file.meta.site.kind == SiteKind::Wasix {
            return self.refuse(seen, "kind wasix needs the app runner on this proxy; this proxy serves static sites (sdt-kind-wasix)".to_string());
        }
        if let Some(early) = self.compare(&file, current, seen)? {
            return Ok(early);
        }
        let memory = index_memory(generated.files.iter().filter_map(|(name, _)| name.strip_prefix("files")).map(|path| (path.len(), azlin_sdt::path::content_type(path).len(), ETAG_BYTES)));
        let rows = generated.files.iter().filter(|(name, _)| name.starts_with("files/")).count();
        if memory > self.limits.site_memory_bytes() {
            return self.refuse(
                seen,
                format!(
                    "the table of the file ({rows} files) would hold {memory} bytes in memory and a site has {} (memory-mb={} shared by sites={}): raise memory-mb, or lower sites",
                    self.limits.site_memory_bytes(),
                    self.limits.memory_mb,
                    self.limits.sites
                ),
            );
        }
        let name = version_name(generated.version, &file.build_id);
        // A folder of its own for each process and thread: a push and the follower of a link may decode the same file at
        // the same time.
        let thread: String = format!("{:?}", std::thread::current().id()).chars().filter(char::is_ascii_digit).collect();
        let partial = self.store.versions_dir().join(format!("{name}.{}-{thread}.partial", std::process::id()));
        let target = self.store.versions_dir().join(&name);
        match decode(&file, &source, &partial) {
            Ok(_) => {}
            Err(failure) if failure.exit == exit::REFUSED => {
                let _ = fs::remove_dir_all(&partial);
                return self.refuse(seen, format!("{} ({})", failure.message, failure.code));
            }
            Err(failure) => return Err(failure),
        }
        let lock = lock_adoption(self.store)?;
        let live = self.live_now()?;
        if let Some(done) = self.compare(&file, live.as_ref(), seen)? {
            let _ = fs::remove_dir_all(&partial);
            return Ok(done);
        }
        let site = put_in_place(&partial, &target, &self.limits)?;
        if pinned.is_none() {
            save_publisher(self.store, &file.sig.publisher)?;
        }
        let staged = Plan::load(self.store)?.mode == Mode::Staged;
        if !staged {
            self.store.set_current(&name)?;
        }
        self.remember(seen)?;
        self.store.prune(self.limits.versions_kept, &name);
        drop(lock);
        Ok(if staged { Outcome::Staged(site) } else { Outcome::Switched(site) })
    }
}
