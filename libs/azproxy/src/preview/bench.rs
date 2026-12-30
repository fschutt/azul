//! Where a preview packs a folder and takes the result: a state folder as a proxy has one, with the one site `local`.
//!
//! The keys are made with the [`Bench`] and end with it, and the folder that [`Own`] makes is gone when the preview ends. After a crash the next preview
//! removes what was left: each preview holds the lock of its folder, and a folder whose lock is free belongs to nobody any more.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{pack::FixedLedger, OwnerKeys, Suite};
use azul_crypto::Rng;
use azul_storage::scratch::Scratch;

use crate::{
    home::Home,
    limits::Limits,
    lock::{self, HomeLock},
    packager::{self, FolderRequest, PhpRequest, Runtime},
    push::{self, Put},
    random,
    site::Site,
    store::{rooms::Base, Store},
};

/// The host name of the site that a preview serves.
pub const LOCAL_SITE: &str = "local";
/// The id of that site in every version, whatever the folder.
const LOCAL_SITE_ID: [u8; 16] = *b"azproxy-local-id";

const PROGRAM: &str = "azproxy preview";
/// How long a preview waits for another one that starts at the same moment.
const START_WAIT: Duration = Duration::from_secs(10);

/// The folder of one running preview.
#[derive(Debug)]
pub struct Own {
    dir: PathBuf,
    lock: Option<HomeLock>,
}

impl Own {
    /// A new folder in the folder for temporary files of this user.
    ///
    /// # Errors
    ///
    /// A failure (74) of the disk, (75) when another preview takes too long to start.
    pub fn make(rng: &mut dyn Rng) -> Result<Own, Failure> {
        let all = Scratch::new("azproxy-preview").checked_dir().map_err(|error| Failure::io("the folder for temporary files", &error))?;
        Own::make_in(&all, rng)
    }

    fn make_in(all: &Path, rng: &mut dyn Rng) -> Result<Own, Failure> {
        // One at a time: a folder that was made and is not locked yet would look like one that was left.
        let _turn = lock::acquire(all, PROGRAM, START_WAIT)?;
        sweep(all);
        let dir = all.join(random::hex_token(rng, 8)?);
        let lock = lock::acquire(&dir, PROGRAM, Duration::ZERO)?;
        Ok(Own { dir, lock: Some(lock) })
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        // Windows removes no file that is open.
        drop(self.lock.take());
        // drop: what stays is removed by the next preview
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Removes the folders in `all` that no running preview holds.
fn sweep(all: &Path) {
    for entry in fs::read_dir(all).into_iter().flatten().flatten() {
        let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_folder && !lock::held(&entry.path()) {
            // drop: a folder that cannot be removed now is tried again by the next preview
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// A version that was packed and taken.
#[derive(Debug)]
pub struct Taken {
    pub site: Site,
    /// What the packager noticed, one sentence each.
    pub notes: Vec<String>,
}

/// The state folder and the keys of a preview.
#[derive(Debug)]
pub struct Bench {
    root: Store,
    home: Home,
    file: PathBuf,
    keys: OwnerKeys,
    limits: Limits,
    /// The number of the next version.
    next: u64,
}

impl Bench {
    /// A state folder in `dir`; the first version that is packed gets the number `first`.
    ///
    /// # Errors
    ///
    /// A failure (74) of the disk or (1) of the random source.
    pub fn in_folder(dir: &Path, first: u64, rng: &mut dyn Rng) -> Result<Bench, Failure> {
        let keys = OwnerKeys::generate(Suite::DEFAULT, rng).map_err(|error| packager::failure(&error))?;
        let state = dir.join("state");
        let root = Base::new(state.clone()).begin(rng)?.store().clone();
        root.ensure_site(LOCAL_SITE)?;
        // A server takes a site with an app only when the socket of its runner is there. This file stands in its place: the files of the site are shown, and
        // the addresses of the app say that a preview does not run it.
        let socket = crate::runner_says::socket_for(&state);
        fs::write(&socket, []).map_err(|error| Failure::io(&socket.display().to_string(), &error))?;
        // A file may be older than the one before, or have its number: nothing here is a release.
        let limits = Limits { refuse_older: false, ..Limits::default() };
        Ok(Bench { root, home: Home::new(dir.join("home")), file: dir.join("page.sdt"), keys, limits, next: first })
    }

    #[must_use]
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The state folder, as `--root` names one.
    #[must_use]
    pub fn root(&self) -> &Path {
        self.root.base_root()
    }

    /// Packs `source` when it is a folder, and takes the file.
    ///
    /// # Errors
    ///
    /// What `azproxy package` and a server refuse (2), with the sentence that says why, and (74) for the disk.
    pub fn take(&mut self, source: &Path, now: u64, rng: &mut dyn Rng) -> Result<Taken, Failure> {
        let (file, notes) = if source.is_dir() { (self.file.clone(), self.pack(source, now, rng)?) } else { (source.to_path_buf(), Vec::new()) };
        let site = self.root.site(LOCAL_SITE)?;
        // The site follows no publisher and no earlier file: somebody else's file is shown as well.
        for (file, what) in [(site.publisher_file(), "the publisher of the preview"), (site.current_file(), "the version of the preview")] {
            match fs::remove_file(file) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(Failure::io(what, &error)),
            }
        }
        let _accepted = push::accept(&site, &self.limits, now, &file, Put::Known)?;
        let dir = site.current()?.ok_or_else(|| Failure::new(exit::FAILED, "preview", "the version was taken and is not there"))?;
        Ok(Taken { site: Site::load_with(&dir, Some(&self.limits))?, notes })
    }

    fn pack(&mut self, folder: &Path, now: u64, rng: &mut dyn Rng) -> Result<Vec<String>, Failure> {
        let version = self.next;
        self.next += 1;
        let request = FolderRequest { folder, out: &self.file, version: Some(version), allow: &[], now, valid_days: None, php: PhpRequest { runtime: Runtime::Preview, public: &[], agreed: None } };
        let mut ledger = FixedLedger { site_id: LOCAL_SITE_ID, highest: None };
        let built = packager::package_with(&self.home, &request, &self.limits.sdt, &self.keys, &mut ledger, rng)?;
        Ok(built.notes.into_iter().chain(built.made.warnings).collect())
    }
}

#[cfg(test)]
#[path = "bench_test.rs"]
mod tests;
