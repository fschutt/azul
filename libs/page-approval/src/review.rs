//! "What this page asks for": what the admin reads, made from the verified package and nothing else. The only words of the sender in it
//! are the name and the note, and they are said as such.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use azlin_sdt::{
    asks::{self, shown, Ask, Asks},
    sdtfile::{self, OpenOptions, SdtFile},
    statements::ENTRY,
    zip::Part,
    FileSource, Limits,
};

use crate::{
    deps::{self, Packages},
    place::digest_of,
    request::SignedRequest,
    Refused,
};

/// A page that was checked: the signature, every digest, the caps, and that it is the file of its request.
pub struct Package {
    /// The private copy that was read.
    pub path: PathBuf,
    pub file: SdtFile,
    pub asks: Asks,
    pub packages: Packages,
    /// The list of the statements, as the package holds it.
    pub statements: Option<String>,
}

/// Opens the `.sdt` file at `path` as a proxy does, and reads every entry against its digest. No byte of the page is run.
///
/// # Errors
///
/// `package` with the sentence of `azlin-sdt` for a file that a proxy would refuse too.
pub fn open_file(path: &Path, publisher: Option<[u8; 32]>, program_version: &str) -> Result<Package, Refused> {
    let refused = |error: azlin_sdt::SdtError| Refused::new("package", format!("{} ({})", error.detail, error.code));
    let source = FileSource::open(path).map_err(refused)?;
    let options = OpenOptions { limits: Limits::default(), program_version: program_version.to_string(), publisher };
    let file = sdtfile::open(&source, &options).map_err(refused)?;
    file.verify_copies(&source).map_err(refused)?;
    let asks = asks::of(&file, &source).map_err(refused)?;
    let packages = Packages::of(&file, &source);
    let statements = match file.index.find(ENTRY) {
        Some(entry) => String::from_utf8(file.read_verified(&source, entry).map_err(refused)?).ok(),
        None => None,
    };
    Ok(Package { path: path.to_path_buf(), file, asks, packages, statements })
}

/// Opens the private copy of the page of `signed`: its digest is taken again, and the package says the same as the request.
///
/// # Errors
///
/// `other-file` when it is not the file that was sent or says something else than the request, and as [`open_file`].
pub fn open_package(path: &Path, signed: &SignedRequest, program_version: &str) -> Result<Package, Refused> {
    let request = &signed.request;
    if digest_of(path)? != (request.file, request.size) {
        return Err(Refused::new("other-file", "the file is not the one that was sent"));
    }
    let package = open_file(path, Some(signed.publisher), program_version)?;
    let version = package.file.meta.generated.as_ref().map(|generated| generated.version);
    if package.file.build_id != request.build || version != Some(request.version) || package.file.meta.site.hosts.first() != Some(&request.host) {
        return Err(Refused::new("other-file", "the page is not the one that the request names"));
    }
    Ok(package)
}

/// One thing the page asks for, and whether the version it is compared with did not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub ask: Ask,
    pub new: bool,
}

/// The version that a page is compared with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Base {
    pub version: u64,
    /// When it was approved, in seconds since 1970.
    pub at: u64,
}

/// How many files differ from the version it is compared with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Files {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
}

/// What the admin reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub signed: SignedRequest,
    /// The name in the package.
    pub site: String,
    pub files: usize,
    /// The size of the files unpacked, in bytes.
    pub unpacked: u64,
    /// The end the signed file names.
    pub ends: Option<u64>,
    /// Everything it asks for, in the order of the groups. `new` is set only when there is a version to compare with.
    pub rows: Vec<Row>,
    /// What the version before asked for and this one does not.
    pub dropped: Vec<Ask>,
    /// What the version before closed and this one leaves open: as much a thing to approve as a new row.
    pub opened: Vec<Ask>,
    pub base: Option<Base>,
    /// The files against the version before.
    pub differ: Option<Files>,
    /// How many packages the lock files name.
    pub packages: usize,
    /// The packages that changed, by the lock files.
    pub package_changes: Vec<deps::Change>,
}

fn digests(file: &SdtFile) -> BTreeMap<&str, &str> {
    file.meta.generated.as_ref().map(|generated| generated.files.iter().filter(|(name, _)| name.starts_with("files/")).map(|(name, digest)| (name.as_str(), digest.as_str())).collect()).unwrap_or_default()
}

impl Review {
    /// The review of `package`, against the package of the version `base` when there is one.
    #[must_use]
    pub fn of(signed: &SignedRequest, package: &Package, base: Option<(&Package, u64)>) -> Review {
        let before = base.map(|(before, _)| before);
        let rows = package.asks.list().iter().map(|ask| Row { ask: ask.clone(), new: ask.group != asks::Group::Closed && before.is_some_and(|before| !before.asks.covers(ask)) }).collect();
        let dropped = before.map(|before| before.asks.added_to(&package.asks).into_iter().cloned().collect()).unwrap_or_default();
        let entries = package.file.index.entries.iter().filter(|entry| entry.part == Part::File);
        let (files, unpacked) = entries.fold((0, 0u64), |(count, sum), entry| (count + 1, sum.saturating_add(entry.unpacked)));
        let differ = before.map(|before| {
            let (old, new) = (digests(&before.file), digests(&package.file));
            Files {
                added: new.keys().filter(|name| !old.contains_key(*name)).count(),
                changed: new.iter().filter(|(name, digest)| old.get(*name).is_some_and(|was| was != *digest)).count(),
                removed: old.keys().filter(|name| !new.contains_key(*name)).count(),
            }
        });
        Review {
            signed: signed.clone(),
            site: shown(&package.file.meta.site.name),
            files,
            unpacked,
            ends: package.file.meta.generated.as_ref().and_then(|generated| generated.valid_until),
            rows,
            dropped,
            opened: before.map(|before| package.asks.opened_over(&before.asks).into_iter().cloned().collect()).unwrap_or_default(),
            base: base.map(|(before, at)| Base { version: before.file.meta.generated.as_ref().map_or(0, |generated| generated.version), at }),
            differ,
            packages: package.packages.len(),
            package_changes: before.map(|before| package.packages.changes(&before.packages)).unwrap_or_default(),
        }
    }

    /// Whether it asks for nothing that the version it is compared with did not ask for. Never true without such a version.
    #[must_use]
    pub fn nothing_new(&self) -> bool {
        self.base.is_some() && self.opened.is_empty() && self.rows.iter().all(|row| !row.new)
    }

    /// The hosts of the page.
    #[must_use]
    pub fn hosts(&self) -> Vec<&str> {
        self.rows.iter().filter(|row| row.ask.group == asks::Group::Host).map(|row| row.ask.word(0)).collect()
    }
}

#[cfg(test)]
#[path = "review_test.rs"]
mod tests;
