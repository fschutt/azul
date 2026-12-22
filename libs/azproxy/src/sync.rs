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
//! 4. The file is taken in as `adopt.rs` says (the checks, the signature, the version rule, the decode, the switch).
//!
//! A public link has its own first steps (`fetch.rs`): one conditional request, then ranges that must still be the
//! same file. Its pass is `LinkSyncer::pass` in `follow.rs`.
//!
//! A refusal is not an error: it is a sentence in `status.txt`, and the live version keeps answering. A
//! failure of the drive or the disk is an error: the status says `down` and the next look tries again.

use std::{
    fs,
    io::Write,
    path::Path,
};

use azdrive_cli::tools::exit::{self, Failure};
use azul_storage::{ByteRange, Drive, DriveError, ObjectInfo};

use crate::{
    limits::Limits,
    place::Place,
    plan::{Mode, Plan},
    adopt::Adopter,
    site::{Live, Site},
    status::{Seen, State, Status},
    store::Store,
};

/// The size of one ranged read.
pub const CHUNK_BYTES: u64 = 4 * 1024 * 1024;

/// What a look found. A look makes one of these and hands it on at once, so the size of the largest
/// variant costs nothing worth a box.
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Outcome {
    /// There is no file at the place.
    Missing,
    /// The file is the one the last look saw, or the live version again.
    Unchanged,
    /// The file changed while it was read.
    Busy,
    /// A new version is live.
    Switched(Site),
    /// A new version was checked and kept, and is not live: the site is in the mode staged.
    Staged(Site),
    /// The file was refused: the sentence says why.
    Refused(String),
    /// The link answered that the page is gone (404 or 410): the status of the answer and the words the server wrote in
    /// its body (shown, never acted on).
    Gone(u16, String),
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
    pub limits: &'a Limits,
}

fn drive_failure(error: &DriveError, what: &str) -> Failure {
    exit::from_drive(error, what)
}

fn same(a: &ObjectInfo, b: &ObjectInfo) -> bool {
    a.size == b.size && a.etag == b.etag && a.modified == b.modified
}

/// Why a version that was taken is not live.
pub(crate) fn staged_words(store: &Store, site: &Site) -> String {
    let why = site.meta.as_deref().and_then(|meta| crate::app_database::waits(store, meta));
    format!("version {} is not live: {}", site.version, why.unwrap_or_else(|| "this site is in the mode staged, and a rollout makes it live".to_string()))
}

/// The pass that follows from what a look found: the status line, written to `state/status.txt`, and the version
/// that went live.
#[must_use]
pub fn pass_of(store: &Store, now: u64, current: Option<&Site>, result: Result<Outcome, Failure>, nothing_yet: &str) -> Pass {
    let live = current.map_or((0, None), |site| (site.version, Some(site.root)));
    let before = Status::load(store).ok().flatten();
    let serving = |note: String| Status { checked: now, state: if current.is_some() { State::Serving } else { State::Waiting }, version: live.0, root: live.1, note };
    let (status, switched) = match result {
        Ok(Outcome::Switched(site)) => (Status { checked: now, state: State::Serving, version: site.version, root: Some(site.root), note: format!("version {} is live ({} files)", site.version, site.files().len()) }, Some(site)),
        Ok(Outcome::Staged(site)) => (serving(staged_words(store, &site)), None),
        Ok(Outcome::Missing) => (serving(if current.is_some() { "the place has no file now; the live version still answers".to_string() } else { nothing_yet.to_string() }), None),
        Ok(Outcome::Gone(code, said)) => (
            serving(format!(
                "the link answered {code}: the page is gone or the link is paused{}; {}",
                if said.is_empty() { String::new() } else { format!(" (the server says: \"{said}\")") },
                if current.is_some() { "the live version still answers" } else { "nothing is live yet" }
            )),
            None,
        ),
        Ok(Outcome::Unchanged) => match before {
            Some(before) if before.state == State::Refused && live.0 == before.version => (Status { checked: now, ..before }, None),
            _ => {
                let held = if Plan::load(store).is_ok_and(|plan| plan.mode == Mode::Staged) { "no version is live yet: this site is in the mode staged, and a rollout record makes a kept version live" } else { "nothing is live yet" };
                (serving(current.map_or_else(|| held.to_string(), |site| format!("version {} is live", site.version))), None)
            }
        },
        Ok(Outcome::Busy) => (serving("the file changed while it was read; the next look reads it again".to_string()), None),
        Ok(Outcome::Refused(why)) => (Status { checked: now, state: State::Refused, version: live.0, root: live.1, note: why }, None),
        Err(failure) => (Status { checked: now, state: State::Down, version: live.0, root: live.1, note: failure.message }, None),
    };
    let _ = status.save(store);
    Pass { status, switched }
}

impl Syncer<'_> {
    fn adopter(&self) -> Adopter<'_> {
        Adopter { store: self.store, limits: self.limits, publisher: self.place.publisher, what: "the place", remember: true, stage: false, now: crate::clock::now(), known: false, key: None }
    }

    /// Looks once, and writes `state/status.txt`.
    #[must_use]
    pub fn pass(&self, now: u64, current: Option<&Site>) -> Pass {
        pass_of(self.store, now, current, self.look(current), "the place has no file yet")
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
        let staged = Plan::load(self.store).is_ok_and(|plan| plan.mode == Mode::Staged);
        if Seen::load(self.store).as_ref() == Some(&seen) && (current.is_some() || refused_before || staged) {
            return Ok(Outcome::Unchanged);
        }
        if info.size > self.limits.sdt.container_bytes {
            return self.adopter().refuse(&seen, format!("the file is {} bytes and the limit is {}: raise it with --limit container-bytes=VALUE", info.size, self.limits.sdt.container_bytes));
        }
        self.store.ensure()?;
        let part = self.store.incoming_dir().join("download.part");
        let result = self.download(key, &info, &part).and_then(|()| match self.drive.head(key) {
            Ok(again) if same(&again, &info) => self.adopter().adopt(&part, &seen, current.map(Live::of).as_ref()),
            Ok(_) | Err(DriveError::NotFound { .. }) => Ok(Outcome::Busy),
            Err(error) => Err(drive_failure(&error, "looking at the place")),
        });
        let _ = fs::remove_file(&part);
        result
    }

    fn download(&self, key: &str, info: &ObjectInfo, part: &Path) -> Result<(), Failure> {
        let mut file = azul_storage::durable::open_private(part, fs::OpenOptions::new().create(true).write(true).truncate(true)).map_err(|error| Failure::io(&part.display().to_string(), &error))?;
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
}

#[cfg(test)]
#[path = "sync_test.rs"]
mod tests;
