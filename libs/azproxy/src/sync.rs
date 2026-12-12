//! One look at the place: is there a newer file than the live version, and is it one this proxy may serve?
//!
//! The rules, in the order they are applied:
//!
//! 1. The object is asked for with `HEAD`. Nothing there: nothing to do. The same size, tag and date as the
//!    last look: nothing to do, whether the last look took it or refused it (a refused file is not fetched
//!    again until it changes).
//! 2. A file over `container-bytes` is refused before a byte is read.
//! 3. The file is read in ranges of 4 MiB into `incoming/download.part`, then asked for with `HEAD` again:
//!    when it changed in between, nothing is taken and the next look starts again.
//! 4. The container is opened with the proxy's key: every check of the format (section 2.14 of the spec) and
//!    the signature, against the publisher's key when one is pinned (by the place file, or by the first
//!    version this proxy took).
//! 5. Against the live version: another site id is refused; an older version is refused (a rollback); the
//!    same version with the same root is the same file again; the same version with another root is refused.
//! 6. Every block is checked, then the files are decoded into `versions/<n>-<root>.partial`, the folder is
//!    renamed, and `state/current` is replaced. Until that last step the old version answers.
//!
//! A refusal is not an error: it is a sentence in `status.txt`, and the live version keeps answering. A
//! failure of the drive or the disk is an error: the status says `down` and the next look tries again.

use std::{
    fs,
    io::Write,
    path::Path,
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{Container, FileSource, Kind, OpenOptions, SdtError};
use azul_storage::{ByteRange, Drive, DriveError, ObjectInfo};

use crate::{
    limits::Limits,
    place::Place,
    site::{decode, Site},
    status::{load_publisher, save_publisher, Seen, State, Status},
    store::{version_name, Store},
};

/// The size of one ranged read.
pub const CHUNK_BYTES: u64 = 4 * 1024 * 1024;

/// What a look found.
#[derive(Debug)]
pub enum Outcome {
    /// There is no file at the place.
    Missing,
    /// The file is the one the last look saw, or the live version again.
    Unchanged,
    /// The file changed while it was read.
    Busy,
    /// A new version is live.
    Switched(Site),
    /// The file was refused: the sentence says why.
    Refused(String),
}

/// What a pass leaves behind.
#[derive(Debug)]
pub struct Pass {
    pub status: Status,
    /// The version that went live in this pass.
    pub switched: Option<Site>,
}

/// Everything a look needs.
pub struct Syncer<'a> {
    pub store: &'a Store,
    pub place: &'a Place,
    pub drive: &'a dyn Drive,
    pub bridge: &'a azlin_sdt::BridgeKey,
    pub limits: &'a Limits,
}

fn io_failure(error: &SdtError) -> Failure {
    Failure::new(exit::IO, "io", error.detail.clone())
}

fn drive_failure(error: &DriveError, what: &str) -> Failure {
    exit::from_drive(error, what)
}

fn same(a: &ObjectInfo, b: &ObjectInfo) -> bool {
    a.size == b.size && a.etag == b.etag && a.modified == b.modified
}

impl Syncer<'_> {
    /// Looks once, and writes `state/status.txt`.
    #[must_use]
    pub fn pass(&self, now: u64, current: Option<&Site>) -> Pass {
        let live = current.map_or((0, None), |site| (site.version, Some(site.root)));
        let before = Status::load(self.store).ok().flatten();
        let serving = |note: String| Status { checked: now, state: if current.is_some() { State::Serving } else { State::Waiting }, version: live.0, root: live.1, note };
        let (status, switched) = match self.look(current) {
            Ok(Outcome::Switched(site)) => (Status { checked: now, state: State::Serving, version: site.version, root: Some(site.root), note: format!("version {} is live ({} files)", site.version, site.files().len()) }, Some(site)),
            Ok(Outcome::Missing) => (serving(if current.is_some() { "the place has no file now; the live version still answers".to_string() } else { "the place has no file yet".to_string() }), None),
            Ok(Outcome::Unchanged) => match before {
                Some(before) if before.state == State::Refused && live.0 == before.version => (Status { checked: now, ..before }, None),
                _ => (serving(current.map_or_else(|| "nothing is live yet".to_string(), |site| format!("version {} is live", site.version))), None),
            },
            Ok(Outcome::Busy) => (serving("the file changed while it was read; the next look reads it again".to_string()), None),
            Ok(Outcome::Refused(why)) => (Status { checked: now, state: State::Refused, version: live.0, root: live.1, note: why }, None),
            Err(failure) => (Status { checked: now, state: State::Down, version: live.0, root: live.1, note: failure.message }, None),
        };
        let _ = status.save(self.store);
        Pass { status, switched }
    }

    /// Looks once.
    ///
    /// # Errors
    ///
    /// A failure of the drive (try later) or of the disk (74).
    pub fn look(&self, current: Option<&Site>) -> Result<Outcome, Failure> {
        let key = self.place.object.as_str();
        let info = match self.drive.head(key) {
            Ok(info) => info,
            Err(DriveError::NotFound { .. }) => return Ok(Outcome::Missing),
            Err(error) => return Err(drive_failure(&error, "looking at the place")),
        };
        let seen = Seen { size: info.size, etag: info.etag.clone(), modified: info.modified };
        let refused_before = Status::load(self.store).ok().flatten().is_some_and(|status| status.state == State::Refused);
        if Seen::load(self.store).as_ref() == Some(&seen) && (current.is_some() || refused_before) {
            return Ok(Outcome::Unchanged);
        }
        if info.size > self.limits.sdt.container_bytes {
            return self.refuse(&seen, format!("the file is {} bytes and the limit is {}: raise it with --limit container-bytes=VALUE", info.size, self.limits.sdt.container_bytes));
        }
        self.store.ensure()?;
        let part = self.store.incoming_dir().join("download.part");
        let result = self.download(key, &info, &part).and_then(|()| match self.drive.head(key) {
            Ok(again) if same(&again, &info) => self.adopt(&part, &seen, current),
            Ok(_) | Err(DriveError::NotFound { .. }) => Ok(Outcome::Busy),
            Err(error) => Err(drive_failure(&error, "looking at the place")),
        });
        let _ = fs::remove_file(&part);
        result
    }

    fn refuse(&self, seen: &Seen, why: String) -> Result<Outcome, Failure> {
        seen.save(self.store)?;
        Ok(Outcome::Refused(why))
    }

    fn refused_by(&self, seen: &Seen, error: &SdtError) -> Result<Outcome, Failure> {
        if matches!(error.kind, Kind::Io) {
            return Err(io_failure(error));
        }
        self.refuse(seen, format!("{} ({})", error.detail, error.code))
    }

    fn download(&self, key: &str, info: &ObjectInfo, part: &Path) -> Result<(), Failure> {
        let mut file = fs::File::create(part).map_err(|error| Failure::io(&part.display().to_string(), &error))?;
        let mut start = 0u64;
        while start < info.size {
            let end = (start + CHUNK_BYTES).min(info.size) - 1;
            let bytes = self.drive.get_range(key, ByteRange::new(start, Some(end))).map_err(|error| drive_failure(&error, "reading the file at the place"))?;
            if bytes.len() as u64 != end - start + 1 {
                return Err(Failure::new(exit::INTEGRITY, "integrity", format!("the drive gave {} bytes for the range {start}-{end}", bytes.len())));
            }
            file.write_all(&bytes).map_err(|error| Failure::io(&part.display().to_string(), &error))?;
            start = end + 1;
        }
        file.sync_all().map_err(|error| Failure::io(&part.display().to_string(), &error))
    }

    fn adopt(&self, part: &Path, seen: &Seen, current: Option<&Site>) -> Result<Outcome, Failure> {
        let source = FileSource::open(part).map_err(|error| io_failure(&error))?;
        let pinned = match self.place.publisher {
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
                return self.refuse(seen, "the file at the place is another site than the one that is live (its site id differs); this proxy follows one site".to_string());
            }
            match container.version().cmp(&live.version) {
                std::cmp::Ordering::Less => return self.refuse(seen, format!("the file is version {} and version {} is live: an older version is refused", container.version(), live.version)),
                std::cmp::Ordering::Equal if container.root() == live.root => {
                    seen.save(self.store)?;
                    return Ok(Outcome::Unchanged);
                }
                std::cmp::Ordering::Equal => return self.refuse(seen, format!("the file is version {} like the live one but holds other content: a version number is used once", live.version)),
                std::cmp::Ordering::Greater => {}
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
        seen.save(self.store)?;
        self.store.prune(self.limits.versions_kept, &name);
        Ok(Outcome::Switched(site))
    }
}

#[cfg(test)]
#[path = "sync_test.rs"]
mod tests;
