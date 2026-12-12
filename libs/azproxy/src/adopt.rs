//! Taking a file into the proxy: the part of a look that is the same whether the file came from a drive, from a
//! public link or from `azproxy push`.
//!
//! The rules, in the order they are applied:
//!
//! 1. The container is opened with the proxy's key: every check of the format (section 2.14 of the spec) and the
//!    signature, against the publisher's key when one is pinned (by the place file, which for a public link is the
//!    `pk` of the link, or by the first version this proxy took).
//! 2. Against the live version: another site id is refused. The same version with the same root is the same file
//!    again. With `refuse-older` (on by default) an older version is refused, and the same version with other
//!    content is refused too; with it off the proxy serves what it is given as long as the signature is valid.
//! 3. Every block is checked, then the files are decoded into `versions/<n>-<root>.partial`, the folder is renamed,
//!    and `state/current` is replaced. Until that last step the old version answers.
//!
//! A refusal is not an error: it is a sentence for `status.txt`, and the live version keeps answering. A failure of
//! the disk is an error.

use std::fs;
use std::path::Path;

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{Container, FileSource, Kind, OpenOptions, SdtError};

use crate::{
    limits::Limits,
    site::{decode, Site},
    status::{load_publisher, save_publisher, Seen},
    store::{version_name, Store},
    sync::Outcome,
};

/// Everything taking a file needs.
pub struct Adopter<'a> {
    pub store: &'a Store,
    pub bridge: &'a azlin_sdt::BridgeKey,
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

    /// Opens, checks and decodes the file at `part`, and switches to it when it is allowed.
    ///
    /// # Errors
    ///
    /// A failure (74) of the disk.
    pub fn adopt(&self, part: &Path, seen: &Seen, current: Option<&Site>) -> Result<Outcome, Failure> {
        let source = FileSource::open(part).map_err(|error| io_failure(&error))?;
        let pinned = match self.publisher {
            Some(key) => Some(key),
            None => load_publisher(self.store)?,
        };
        let options = OpenOptions { limits: self.limits.sdt.clone(), publisher: pinned };
        let container = match Container::open(source, &self.bridge.slot_secret, &options) {
            Ok(container) => container,
            Err(error) => return self.refused_by(seen, &error),
        };
        if let Some(live) = current {
            if container.manifest().site_id != live.site_id {
                return self.refuse(seen, format!("the file at {} is another site than the one that is live (its site id differs); this proxy follows one site", self.what));
            }
            match container.version().cmp(&live.version) {
                std::cmp::Ordering::Equal if container.root() == live.root => {
                    self.remember(seen)?;
                    return Ok(Outcome::Unchanged);
                }
                std::cmp::Ordering::Less if self.limits.refuse_older => return self.refuse(seen, format!("the file is version {} and version {} is live: an older version is refused (the setting refuse-older is on)", container.version(), live.version)),
                std::cmp::Ordering::Equal if self.limits.refuse_older => return self.refuse(seen, format!("the file is version {} like the live one but holds other content: a version number is used once (the setting refuse-older is on)", live.version)),
                _ => {}
            }
        }
        if let Err(error) = container.verify() {
            return self.refused_by(seen, &error);
        }
        let name = version_name(container.version(), &container.root());
        let partial = self.store.versions_dir().join(format!("{name}.partial"));
        let target = self.store.versions_dir().join(&name);
        decode(&container, &partial)?;
        if target.exists() {
            fs::remove_dir_all(&target).map_err(|error| Failure::io(&target.display().to_string(), &error))?;
        }
        fs::rename(&partial, &target).map_err(|error| Failure::io(&target.display().to_string(), &error))?;
        let site = Site::load(&target)?;
        if pinned.is_none() {
            if let Some(signer) = container.signed_by() {
                save_publisher(self.store, &signer)?;
            }
        }
        self.store.set_current(&name)?;
        self.remember(seen)?;
        self.store.prune(self.limits.versions_kept, &name);
        Ok(Outcome::Switched(site))
    }
}
