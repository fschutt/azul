//! Immutable records under a union ref: the machinery of the identities and of the drain state of a
//! source.
//!
//! A record is a byte string of canonical CBOR. Its file is `<dir>/<content id>.cbor`, where the
//! content id is the hash of the bytes (through the [`PackHasher`] seam, SHA-384 unless said
//! otherwise). A record never changes; a newer version of "the same thing" is a new file, and the
//! reader picks the newest by a time inside the record. So two clones that write at the same time
//! never disagree about a path, and the merge of their trees is the union
//! ([`crate::store::is_union_ref`]).

use std::collections::BTreeSet;

use crate::algs::{default_hash, HashId};
use crate::ops::{id_text, parse_id_text, OpsError, PackHasher};
use crate::store::{
    AppendReport, CommitId, ShardRepo, ShardStore, Skipped, StoreError, MAX_ATTEMPTS,
};

/// The most records one load reads from one folder.
pub const MAX_RECORDS: usize = 1_000_000;
/// The biggest record.
pub const MAX_RECORD_BYTES: usize = 64 * 1024;

/// The path of a record.
#[must_use]
pub fn record_path(dir: &str, id: &HashId) -> String {
    format!("{dir}/{}.cbor", id_text(id))
}

/// The content id of a record's file name; `None` for anything else.
#[must_use]
pub fn parse_record_path(dir: &str, path: &str) -> Option<HashId> {
    let name = path.strip_prefix(dir)?.strip_prefix('/')?;
    if name.contains('/') {
        return None;
    }
    parse_id_text(name.strip_suffix(".cbor")?)
}

/// The id of `bytes` under the default hash.
///
/// # Errors
///
/// [`OpsError::HashUnknown`] when the hasher does not implement it.
pub fn content_id(bytes: &[u8], hasher: &dyn PackHasher) -> Result<HashId, OpsError> {
    let alg = default_hash().id();
    let digest = hasher
        .digest(alg, bytes)
        .ok_or(OpsError::HashUnknown(alg))?;
    Ok(HashId { alg, digest })
}

/// What a read of one folder found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordsRead {
    /// The records and their ids, ordered by id.
    pub records: Vec<(HashId, Vec<u8>)>,
    /// Files that are no records, or whose bytes do not match their name.
    pub skipped: Vec<Skipped>,
    /// Records whose hash this build cannot compute: kept, not checked.
    pub unverified: usize,
    /// More files than [`MAX_RECORDS`]: the rest was not read.
    pub cut: bool,
}

impl<R: ShardRepo> ShardStore<R> {
    /// Writes records into the folder `dir` of the ref `name`. What the folder has already is not
    /// written again; a ref that moved meanwhile is read again and retried.
    ///
    /// # Errors
    ///
    /// [`StoreError::Limit`] for a record over [`MAX_RECORD_BYTES`], [`StoreError::Ops`] for a hash
    /// this build lacks, [`StoreError::Busy`], or what the repository says.
    pub fn add_records(
        &mut self,
        name: &str,
        dir: &str,
        records: &[Vec<u8>],
        hasher: &dyn PackHasher,
    ) -> Result<AppendReport, StoreError> {
        let mut files: Vec<(String, &Vec<u8>)> = Vec::new();
        for bytes in records {
            if bytes.len() > MAX_RECORD_BYTES {
                return Err(StoreError::Limit(format!(
                    "a record of {} bytes (the most is {MAX_RECORD_BYTES})",
                    bytes.len()
                )));
            }
            let id = content_id(bytes, hasher)?;
            let path = record_path(dir, &id);
            if !files.iter().any(|(p, _)| *p == path) {
                files.push((path, bytes));
            }
        }
        let mut report = AppendReport::default();
        if files.is_empty() {
            return Ok(report);
        }
        for _ in 0..MAX_ATTEMPTS {
            let tip = self.repo.ref_tip(name)?;
            let have: BTreeSet<String> = self
                .files_of(tip.as_ref())?
                .into_iter()
                .map(|f| f.path)
                .collect();
            let add: Vec<(String, Vec<u8>)> = files
                .iter()
                .filter(|(path, _)| !have.contains(path))
                .map(|(path, bytes)| (path.clone(), (*bytes).clone()))
                .collect();
            if add.is_empty() {
                report.existing = files.len();
                return Ok(report);
            }
            let message = format!("azlin: {} records", add.len());
            match self
                .repo
                .commit_add(name, tip.as_ref(), &[], &add, &message)
            {
                Ok(_) => {
                    report.existing = files.len() - add.len();
                    report.written = add.len();
                    report.commits = 1;
                    return Ok(report);
                }
                Err(StoreError::Moved) => {}
                Err(e) => return Err(e),
            }
        }
        Err(StoreError::Busy(name.to_string()))
    }

    /// Reads the records of the folder `dir` of the ref `name` (none when the ref is not there).
    ///
    /// # Errors
    ///
    /// What the repository says.
    pub fn read_records(
        &self,
        name: &str,
        dir: &str,
        hasher: &dyn PackHasher,
    ) -> Result<RecordsRead, StoreError> {
        let mut out = RecordsRead::default();
        let tip: Option<CommitId> = self.repo.ref_tip(name)?;
        let mut wanted = Vec::new();
        let folder = format!("{dir}/");
        for file in self.files_of(tip.as_ref())? {
            if !file.path.starts_with(&folder) {
                continue;
            }
            match parse_record_path(dir, &file.path) {
                Some(id) => wanted.push((file, id)),
                None => out.skipped.push(Skipped {
                    path: file.path,
                    code: "store-not-a-record",
                }),
            }
        }
        if wanted.len() > MAX_RECORDS {
            wanted.truncate(MAX_RECORDS);
            out.cut = true;
        }
        let blobs: Vec<String> = wanted.iter().map(|(f, _)| f.blob.clone()).collect();
        let bytes = self.repo.read_blobs(&blobs)?;
        for ((file, id), bytes) in wanted.into_iter().zip(bytes) {
            match hasher.digest(id.alg, &bytes) {
                Some(digest) if digest == id.digest => {}
                Some(_) => {
                    out.skipped.push(Skipped {
                        path: file.path,
                        code: "store-bad-hash",
                    });
                    continue;
                }
                None => out.unverified += 1,
            }
            out.records.push((id, bytes));
        }
        out.records.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }
}

#[cfg(test)]
#[path = "records_test.rs"]
mod records_test;
