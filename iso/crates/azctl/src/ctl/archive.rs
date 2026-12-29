//! `azctl archive`: the cold archive of drives that stayed unpaid past their read-only time.
//!
//! The token server locks such a drive (nothing is read or written any more) and lists it in
//! `drive_archives`. Its files then move from the live servers to an offline disk (a USB disk in
//! a drawer, no replication), in four steps an operator runs:
//!
//! 1. `export <drive> --to <dir>` copies every object of the bucket as the nodes hold it - the
//!    bytes the app encrypted and compressed; Azlin has no key to open them and never tries - one
//!    file per object, with a manifest (each object's key, size, headers and BLAKE3) and a
//!    summary signed by a token-master generation. The index records the disk's label, the
//!    folder and the day.
//! 2. `verify <drive>` reads the archive back: the summary's signature, the manifest's hash,
//!    every object's bytes; and, while the live copy is there, that it holds nothing the archive
//!    lacks. Only then the index row gets a token master's MAC over what was checked.
//! 3. `release-live <drive>` drops the live copy, and only with that MAC: it writes the signed
//!    knob a block's leader needs before it purges a locked bucket. That is a move, not a
//!    deletion - the archive holds every object, and the index says where.
//! 4. `import <drive> --from <dir>` brings the files back once the owner proved the drive is
//!    theirs and paid (the token server set it `restore_pending`): every object written again and
//!    read back against its BLAKE3, then the drive opens.
//!
//! `list` is the operator's review list: every unpaid drive with its timeline (grace, read-only,
//! the day it locks), its archive and what to do next. An archive is the one offline copy, on one
//! disk, with no promised time of keeping (the owner, 2026-10-29); nothing here deletes one, and
//! nothing does on its own: an operator does, by hand.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use azlin_proto::args;
use azlin_proto::creds::Perms;
use azlin_proto::hrana::{Row, Tx, TxError};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig;
use azlin_proto::s3req::{parse_list_v2, xml_text, ListedObject, S3Client};
use azlin_proto::units::{
    deadline_for, ByteSize, OperatorClock, PartPlan, Secs, Throughput, UnixSecs,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::config;
use super::control::Ctl;
use super::drives::operator;
use super::out::{self, Action};
use super::target::{Target, TargetKind, Targets};
use super::testing::{header, send};
use azinit::util::now;

/// The archive format this build writes and reads.
pub const FORMAT: &str = "azlin-archive-v1";
/// The archive's files beside its objects.
pub const MANIFEST: &str = "manifest.json";
pub const SUMMARY: &str = "summary.json";
pub const CONTROL: &str = "control.json";
pub const README: &str = "README.txt";
/// Objects up to this size are copied in one request, bigger ones in ranges and parts of it
/// (larger parts past 625 GiB, [`super::fleet::part_plan`]): the memory one transfer holds.
pub const PART: ByteSize = ByteSize::mib(64);
/// Operator credentials are made again after this long (they last longer).
const CREDS_FOR_SECS: i64 = 3600;

/// What the review list says about reaching a drive's owner: the truth, which is that Azlin has
/// no way but the app. No personal data is kept with a drive.
pub const CONTACT: &str = "none on file: Azlin keeps no name, email or address with a drive and never links a payment to one (D37); the owner is told in the app - its reminders 30, 7 and 1 days before each step, the banner over the drive and the drive's status";

// ---- the archive on disk ---------------------------------------------------------------------

/// One object of an archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestObject {
    /// Its number, from 1: its file is [`object_file`] of it, never a name from its key.
    pub n: u64,
    pub key: String,
    pub size: u64,
    /// BLAKE3 of its bytes, hex.
    pub blake3: String,
    /// The ETag and the time the node listed it with.
    pub etag: String,
    pub last_modified: String,
    pub content_type: String,
    /// The headers it is written back with: `x-amz-meta-*`, cache-control, content-disposition,
    /// content-encoding, lower case.
    pub headers: Vec<(String, String)>,
}

/// The archive's manifest: what it holds, object by object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub drive: String,
    pub bucket: String,
    pub block_id: i64,
    /// When the drive was locked: nothing changed in it after that.
    pub locked_at: i64,
    pub exported_at: i64,
    pub exported_by: String,
    pub objects: Vec<ManifestObject>,
}

/// The archive's summary: its counts and the manifest's hash, signed by a token-master
/// generation, so an archive found on a disk years later tells whether it is ours and whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub format: String,
    pub drive: String,
    pub bucket: String,
    pub locked_at: i64,
    pub exported_at: i64,
    pub objects: u64,
    pub bytes: u64,
    /// BLAKE3 of `manifest.json` as written, hex.
    pub manifest_blake3: String,
    /// The generation that signed, and its Ed25519 public key (base64).
    pub generation: u32,
    pub public_key: String,
    /// Ed25519 over [`summary_msg`], base64.
    pub signature: String,
}

/// What a summary's signature covers.
pub fn summary_msg(s: &Summary) -> Vec<u8> {
    rowsig::Msg::new("archive_summary")
        .text(&s.format)
        .text(&s.drive)
        .text(&s.bucket)
        .int(s.locked_at)
        .int(s.exported_at)
        .int(i64::try_from(s.objects).unwrap_or(i64::MAX))
        .int(i64::try_from(s.bytes).unwrap_or(i64::MAX))
        .text(&s.manifest_blake3)
        .bytes()
}

/// The file of object `n` in an archive: a thousand to a folder.
pub fn object_file(n: u64) -> String {
    format!("objects/{:05}/{:08}.obj", n / 1000, n)
}

/// The folder an export makes on the disk: the drive and the day (`d_k3f9-20261024`).
pub fn archive_dir_name(drive: &str, at: i64) -> String {
    let (y, m, d, _, _, _) = azlin_proto::time::parts(at);
    format!("{drive}-{y:04}{m:02}{d:02}")
}

/// The label of the disk `path` is on, when the path says it: `/Volumes/<label>/...` (macOS),
/// `/media/<user>/<label>/...` and `/run/media/<user>/<label>/...` (Linux desktops),
/// `/mnt/<label>/...`.
pub fn disk_label_of(path: &Path) -> Option<String> {
    let parts: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let label = match parts
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["Volumes", label, ..] | ["mnt", label, ..] => label.to_string(),
        ["media", _, label, ..] | ["run", "media", _, label, ..] => label.to_string(),
        _ => return None,
    };
    Some(label).filter(|l| !l.trim().is_empty())
}

/// One object's file of an archive being written: its bytes as they come, hashed on the way.
pub struct ObjectWriter {
    file: std::fs::File,
    hasher: blake3::Hasher,
    size: u64,
}

impl ObjectWriter {
    /// The file of object `n` under `root`, new (an archive never overwrites a file).
    pub fn create(root: &Path, n: u64) -> anyhow::Result<ObjectWriter> {
        let path = root.join(object_file(n));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        Ok(ObjectWriter {
            file,
            hasher: blake3::Hasher::new(),
            size: 0,
        })
    }

    pub fn write(&mut self, data: &[u8]) -> anyhow::Result<()> {
        self.file.write_all(data)?;
        self.hasher.update(data);
        self.size += data.len() as u64;
        Ok(())
    }

    /// Written to the disk: its size and BLAKE3.
    pub fn finish(self) -> anyhow::Result<(u64, String)> {
        self.file.sync_all()?;
        Ok((self.size, self.hasher.finalize().to_hex().to_string()))
    }
}

/// A file opened to be read back from the MEDIUM, not from the operating system's file cache, and
/// whether that worked (REVIEW28 C1-18). The export wrote the bytes and synced them; a verify that
/// reads them back through the cache can pass although the offline disk holds other bytes, and its
/// MAC is what `release-live` drops the live copy on. macOS: `F_NOCACHE` on the descriptor. Linux:
/// the file's cached pages are dropped (`POSIX_FADV_DONTNEED`) before the first read. Elsewhere (and
/// when the call fails) the read is the plain one and the answer says so: the verify's document
/// carries a warning then.
fn open_uncached(path: &Path) -> std::io::Result<(std::fs::File, bool)> {
    let f = std::fs::File::open(path)?;
    let bypassed = bypass_page_cache(&f);
    Ok((f, bypassed))
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn bypass_page_cache(f: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    // SAFETY: F_NOCACHE takes an int flag and touches no memory of ours; the descriptor is open
    // for the length of the call.
    unsafe { libc::fcntl(f.as_raw_fd(), libc::F_NOCACHE, 1) != -1 }
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn bypass_page_cache(f: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    // SAFETY: posix_fadvise reads no memory of ours; it drops the clean cached pages of the file.
    unsafe { libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) == 0 }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn bypass_page_cache(_: &std::fs::File) -> bool {
    false
}

/// A whole file read from the medium ([`open_uncached`]) and whether the cache was bypassed.
fn read_uncached(path: &Path) -> std::io::Result<(Vec<u8>, bool)> {
    let (mut f, bypassed) = open_uncached(path)?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)?;
    Ok((bytes, bypassed))
}

/// BLAKE3 and size of a file, read in pieces from the medium ([`open_uncached`]), and whether the
/// file cache was bypassed.
pub fn hash_file(path: &Path) -> anyhow::Result<(u64, String, bool)> {
    let (mut f, bypassed) =
        open_uncached(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, hasher.finalize().to_hex().to_string(), bypassed))
}

/// Writes a file new and to the disk.
fn write_new(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}

/// What the archive keeps of the drive besides its files: the facts a person needs to know
/// what it is, never a secret (no keys, no tokens).
pub fn control_doc(f: &Facts, a: &ArchiveRow) -> serde_json::Value {
    json!({
        "drive": f.drive,
        "bucket": f.bucket,
        "block_id": f.block_id,
        "tier": f.tier,
        "quota_bytes": f.quota_bytes,
        "retention_days": f.retention_days,
        "period_until": f.period_until.map(azlin_proto::time::rfc3339),
        "locked_at": azlin_proto::time::rfc3339(a.locked_at),
    })
}

/// The README an archive carries: what it is, for whoever finds the disk.
pub fn readme(m: &Manifest) -> String {
    format!(
        "Azlin cold archive ({FORMAT})\n\n\
         Drive {} (bucket {}), locked on {} because it stayed unpaid past its read-only time.\n\
         Exported on {} by {}: {} objects.\n\n\
         The objects are the bytes the drive's app encrypted and compressed; Azlin has no key to\n\
         open them. manifest.json names each object's key, size, headers and BLAKE3;\n\
         summary.json is signed by a token-master generation of Azlin's control plane.\n\n\
         This is the one offline copy of the drive's files: keep it safe. Nothing deletes it on\n\
         its own; only an operator deletes it, by hand.\n\
         Check it:  azctl archive verify {} --from <this folder>\n\
         Bring it back (after its owner proved it and paid):  azctl archive import {} --from <this folder>\n",
        m.drive,
        m.bucket,
        azlin_proto::time::rfc3339(m.locked_at),
        azlin_proto::time::rfc3339(m.exported_at),
        m.exported_by,
        m.objects.len(),
        m.drive,
        m.drive,
    )
}

/// Finishes an archive whose object files are written: the manifest, the signed summary, the
/// drive's facts and the README, each a new file synced to the disk. The summary it signed.
pub fn finish_archive(
    root: &Path,
    manifest: &Manifest,
    control: &serde_json::Value,
    master: &MasterKey,
) -> anyhow::Result<Summary> {
    let manifest_bytes = serde_json::to_vec_pretty(manifest)?;
    write_new(&root.join(MANIFEST), &manifest_bytes)?;
    let mut s = Summary {
        format: FORMAT.to_string(),
        drive: manifest.drive.clone(),
        bucket: manifest.bucket.clone(),
        locked_at: manifest.locked_at,
        exported_at: manifest.exported_at,
        objects: manifest.objects.len() as u64,
        bytes: manifest.objects.iter().map(|o| o.size).sum(),
        manifest_blake3: blake3::hash(&manifest_bytes).to_hex().to_string(),
        generation: master.gen,
        public_key: master.public_b64(),
        signature: String::new(),
    };
    s.signature = master.sign_row(&summary_msg(&s));
    write_new(&root.join(SUMMARY), &serde_json::to_vec_pretty(&s)?)?;
    write_new(&root.join(CONTROL), &serde_json::to_vec_pretty(control)?)?;
    write_new(&root.join(README), readme(manifest).as_bytes())?;
    Ok(s)
}

/// An archive that read back whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Checked {
    pub summary: Summary,
    pub manifest: Manifest,
    /// Every file was read from the medium, not through the operating system's file cache
    /// ([`open_uncached`]); false where that is not possible, and then the read-back proves less.
    pub from_the_medium: bool,
}

/// Why [`check_archive`] has no [`Checked`] to give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotChecked {
    /// The archive is not whole: every problem found.
    Problems(Vec<String>),
    /// The run was told to stop between two object files: the rest was not read, so nothing is
    /// known of it (X-DELTA-STRUCT-KIT-1: a read-back of a full disk had no place to stop at).
    Stopped,
}

impl NotChecked {
    /// The problems found; none for a stop.
    #[must_use]
    pub fn problems(&self) -> &[String] {
        match self {
            NotChecked::Problems(p) => p,
            NotChecked::Stopped => &[],
        }
    }
}

/// Reads the archive at `root` back: its summary signed by one of `trusted` (Ed25519 public keys,
/// base64), its manifest the one the summary names, every object file the size and BLAKE3 the
/// manifest says, the counts the summary's. Every problem found, not only the first. A run that
/// was told to stop ends between two object files ([`NotChecked::Stopped`]): the files of a locked
/// drive take hours to read back, and the stop must not wait for the last.
///
/// # Errors
/// [`NotChecked`].
pub fn check_archive(root: &Path, trusted: &[String]) -> Result<Checked, NotChecked> {
    let mut problems = Vec::new();
    let medium = std::cell::Cell::new(true);
    let read = |name: &str| -> Result<Vec<u8>, String> {
        let (bytes, bypassed) =
            read_uncached(&root.join(name)).map_err(|e| format!("{name}: {e}"))?;
        medium.set(medium.get() && bypassed);
        Ok(bytes)
    };
    let summary: Summary = match read(SUMMARY).and_then(|b| {
        serde_json::from_slice(&b).map_err(|e| format!("{SUMMARY} does not read: {e}"))
    }) {
        Ok(s) => s,
        Err(e) => return Err(NotChecked::Problems(vec![e])),
    };
    let manifest_bytes = match read(MANIFEST) {
        Ok(b) => b,
        Err(e) => return Err(NotChecked::Problems(vec![e])),
    };
    if summary.format != FORMAT {
        problems.push(format!(
            "format {:?}, this build reads {FORMAT}",
            summary.format
        ));
    }
    if !trusted.iter().any(|k| k == &summary.public_key) {
        problems.push(format!(
            "the summary is signed by generation {} with a key that is not ours",
            summary.generation
        ));
    }
    let signed = azlin_proto::keys::ed::verify_b64(
        &summary.public_key,
        &summary_msg(&summary),
        &summary.signature,
    );
    if signed.is_err() {
        problems.push("the summary's signature does not verify".to_string());
    }
    let hash = blake3::hash(&manifest_bytes).to_hex().to_string();
    if hash != summary.manifest_blake3 {
        problems.push(format!(
            "manifest.json is not the one the summary names ({hash}, signed {})",
            summary.manifest_blake3
        ));
    }
    let manifest: Manifest = match serde_json::from_slice(&manifest_bytes) {
        Ok(m) => m,
        Err(e) => {
            problems.push(format!("{MANIFEST} does not read: {e}"));
            return Err(NotChecked::Problems(problems));
        }
    };
    if manifest.drive != summary.drive || manifest.bucket != summary.bucket {
        problems.push("the manifest names another drive than the summary".to_string());
    }
    let bytes: u64 = manifest.objects.iter().map(|o| o.size).sum();
    if manifest.objects.len() as u64 != summary.objects || bytes != summary.bytes {
        problems.push(format!(
            "the manifest holds {} objects of {bytes} bytes, the summary says {} of {}",
            manifest.objects.len(),
            summary.objects,
            summary.bytes
        ));
    }
    for (i, o) in manifest.objects.iter().enumerate() {
        // between two object files, as every loop of this file that takes hours
        if crate::ctx::cancelled() {
            return Err(NotChecked::Stopped);
        }
        if o.n != i as u64 + 1 {
            problems.push(format!("object {} is numbered {}", i + 1, o.n));
            continue;
        }
        match hash_file(&root.join(object_file(o.n))) {
            Ok((size, hash, bypassed)) => {
                medium.set(medium.get() && bypassed);
                if size != o.size {
                    problems.push(format!(
                        "{:?}: {size} bytes on disk, {} in the manifest",
                        o.key, o.size
                    ));
                } else if hash != o.blake3 {
                    problems.push(format!("{:?}: its bytes are not the ones exported", o.key));
                }
            }
            Err(e) => problems.push(format!("{:?}: {e}", o.key)),
        }
    }
    if problems.is_empty() {
        Ok(Checked {
            summary,
            manifest,
            from_the_medium: medium.get(),
        })
    } else {
        Err(NotChecked::Problems(problems))
    }
}

/// The error of a stop between two steps of an archive command: the typed stop
/// ([`crate::ctx::Cancelled`], so a caller and the window know it is one), with `left`, what the
/// command left behind, in words. `e` unchanged when it is no stop.
fn noting_a_stop(e: anyhow::Error, left: impl FnOnce() -> String) -> anyhow::Error {
    if crate::ctx::was_cancelled(&e) {
        e.context(left())
    } else {
        e
    }
}

/// The live objects an archive lacks or holds otherwise: what an export missed. Nothing can
/// change in a locked bucket, so every live object is in the manifest as it was listed.
pub fn missing_from_archive(manifest: &Manifest, live: &[ListedObject]) -> Vec<String> {
    let held: std::collections::HashMap<&str, &ManifestObject> = manifest
        .objects
        .iter()
        .map(|o| (o.key.as_str(), o))
        .collect();
    live.iter()
        .filter_map(|l| match held.get(l.key.as_str()) {
            None => Some(format!("{:?} is live but not in the archive", l.key)),
            Some(o) if o.size != l.size || o.etag != l.etag => {
                Some(format!("{:?} changed since the export", l.key))
            }
            Some(_) => None,
        })
        .collect()
}

// ---- the index -------------------------------------------------------------------------------

/// A drive's newest row in the archive's index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveRow {
    pub locked_at: i64,
    /// `locked`, `restore_pending` or `restored`.
    pub state: String,
    pub disk_label: Option<String>,
    pub disk_path: Option<String>,
    pub exported_at: Option<i64>,
    pub exported_by: Option<String>,
    pub objects: Option<i64>,
    pub bytes: Option<i64>,
    pub manifest_blake3: Option<String>,
    pub verified_at: Option<i64>,
    pub released_at: Option<i64>,
    /// A token master's MAC of the verified export ([`export_msg`]).
    pub mac: Option<String>,
    pub proof_at: Option<i64>,
    pub proof_key: Option<String>,
    pub restore_requested_at: Option<i64>,
    pub restored_at: Option<i64>,
}

/// The index row in `r`, whose columns may carry a prefix (`a_` when joined with its drive).
fn archive_of(r: &Row<'_>, prefix: &str) -> ArchiveRow {
    let c = |name: &str| format!("{prefix}{name}");
    ArchiveRow {
        locked_at: r.i64(&c("locked_at")),
        state: r.str(&c("state")),
        disk_label: r.opt_str(&c("disk_label")),
        disk_path: r.opt_str(&c("disk_path")),
        exported_at: r.opt_i64(&c("exported_at")),
        exported_by: r.opt_str(&c("exported_by")),
        objects: r.opt_i64(&c("objects")),
        bytes: r.opt_i64(&c("bytes")),
        manifest_blake3: r.opt_str(&c("manifest_blake3")),
        verified_at: r.opt_i64(&c("verified_at")),
        released_at: r.opt_i64(&c("released_at")),
        mac: r.opt_str(&c("mac")),
        proof_at: r.opt_i64(&c("proof_at")),
        proof_key: r.opt_str(&c("proof_key")),
        restore_requested_at: r.opt_i64(&c("restore_requested_at")),
        restored_at: r.opt_i64(&c("restored_at")),
    }
}

/// What the index row's MAC covers: the verified export, so that only an export that was read
/// back whole can drop a live copy (a database writer cannot fake one).
#[allow(clippy::too_many_arguments)]
pub fn export_msg(
    drive: &str,
    locked_at: i64,
    disk_label: &str,
    disk_path: &str,
    manifest_blake3: &str,
    objects: i64,
    bytes: i64,
    verified_at: i64,
) -> Vec<u8> {
    rowsig::Msg::new("drive_archives")
        .text(drive)
        .int(locked_at)
        .text(disk_label)
        .text(disk_path)
        .text(manifest_blake3)
        .int(objects)
        .int(bytes)
        .int(verified_at)
        .bytes()
}

/// An export that was read back whole, as the index's MAC says: the only thing
/// [`release_live`] drops a live copy with. Made by [`VerifiedExport::of`] alone: its fields are
/// private and it has no `Deserialize`, so no document, no window and no test outside this module
/// builds one from words (REVIEW28 X-AR1-19: public fields and `Deserialize` made the proof
/// forgeable). It serialises, for the plan's details, and that is all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VerifiedExport {
    drive: String,
    locked_at: UnixSecs,
    disk_label: String,
    disk_path: String,
    manifest_blake3: String,
    objects: i64,
    bytes: ByteSize,
    verified_at: UnixSecs<OperatorClock>,
}

impl VerifiedExport {
    /// The verified export of `drive`'s row `a`, when a token master among `masters` MAC'd it.
    pub fn of(
        drive: &str,
        a: &ArchiveRow,
        masters: &[MasterKey],
    ) -> Result<VerifiedExport, String> {
        let (Some(label), Some(path), Some(hash), Some(objects), Some(bytes)) = (
            a.disk_label.clone(),
            a.disk_path.clone(),
            a.manifest_blake3.clone(),
            a.objects,
            a.bytes,
        ) else {
            return Err(format!(
                "drive {drive} has no export: `azctl archive export {drive} --to <dir>`"
            ));
        };
        let Some(verified_at) = a.verified_at else {
            return Err(format!(
                "the export of drive {drive} was not read back: `azctl archive verify {drive}`"
            ));
        };
        let msg = export_msg(
            drive,
            a.locked_at,
            &label,
            &path,
            &hash,
            objects,
            bytes,
            verified_at,
        );
        if !rowsig::mac_ok(masters, &msg, a.mac.as_deref()) {
            return Err(format!(
                "the index row of drive {drive} carries no MAC of ours over its verified export: `azctl archive verify {drive}` again"
            ));
        }
        Ok(VerifiedExport {
            drive: drive.to_string(),
            locked_at: UnixSecs::new(a.locked_at),
            disk_label: label,
            disk_path: path,
            manifest_blake3: hash,
            objects,
            bytes: ByteSize::from_i64(bytes).unwrap_or(ByteSize::ZERO),
            verified_at: UnixSecs::new(verified_at),
        })
    }
}

/// A drive and its newest archive as the commands need them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Facts {
    pub drive: String,
    pub bucket: String,
    pub block_id: i64,
    /// The block's S3 endpoint.
    pub endpoint: String,
    pub status: String,
    pub tier: String,
    pub quota_bytes: i64,
    pub retention_days: i64,
    pub period_until: Option<i64>,
    /// The bucket row says it is locked (the nodes serve it to the operator only).
    pub bucket_locked: bool,
    pub archive: Option<ArchiveRow>,
}

const FACTS_SQL: &str = "select d.id, d.bucket, d.status, d.tier, d.quota_bytes, d.period_until, d.version, d.mac, d.block_id, b.block_id as bucket_block, b.read_only as bucket_read_only, b.read_only_reason as bucket_reason, b.retention_days as bucket_retention from drives d left join buckets b on b.name = d.bucket where d.id = ? and d.deleted_at is null";
const ARCHIVE_SQL: &str =
    "select * from drive_archives where drive = ? order by locked_at desc limit 1";

/// The facts of `drive`. Its entitlement (status, tier, quota, period) is read only as its MAC
/// vouches for it (WO-1): the steps that follow - an export, a check, the release that drops the
/// live copy, an import - are decided from it, and a row a control-database writer changed is
/// refused here, never acted on.
pub async fn facts(ctl: &Ctl, drive: &str) -> anyhow::Result<Facts> {
    let rows = ctl.client.query(FACTS_SQL, args![drive]).await?;
    let r = rows
        .first()
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no drive {drive}")))?;
    let held = ctl.token_masters()?;
    let trust = azlin_proto::rowsig::DriveRow::of(&r)?.trust(&held);
    // against the requirement the token server is deployed with beside the knob's row, which a writer can delete (X-DELTA-MONEY11-4)
    let macs = ctl.drive_macs(&held)?;
    let required = azlin_proto::rowsig::drive_mac_required(&ctl.client, macs).await?;
    if !trust.allows(required) {
        return Err(out::err(
            out::REFUSED,
            format!(
                "drive {drive}: its record's MAC does not verify ({trust:?}); nothing is done on a record a database writer may have changed - find out who wrote it; `azctl secrets anchor` MACs the rows a held master vouched for"
            ),
        ));
    }
    let archive = ctl.client.query(ARCHIVE_SQL, args![drive]).await?;
    // the requests that carry our signature go to the endpoint of a block of ours
    let block = ctl
        .block_by_id(
            r.opt_i64("bucket_block")
                .unwrap_or_else(|| r.i64("block_id")),
        )
        .await?;
    Ok(Facts {
        drive: r.str("id"),
        bucket: r.str("bucket"),
        block_id: block.id,
        endpoint: block.endpoint.clone(),
        status: r.str("status"),
        tier: r.str("tier"),
        quota_bytes: r.i64("quota_bytes"),
        retention_days: r.opt_i64("bucket_retention").unwrap_or(14),
        period_until: r.opt_i64("period_until"),
        bucket_locked: r.opt_i64("bucket_read_only").unwrap_or(0) == 1
            && r.opt_str("bucket_reason").as_deref() == Some("archived"),
        archive: archive.first().map(|a| archive_of(&a, "")),
    })
}

/// The archive row of a locked drive, or why the command does not apply.
fn locked_archive<'a>(f: &'a Facts, what: &str) -> anyhow::Result<&'a ArchiveRow> {
    if !matches!(f.status.as_str(), "archived" | "restore_pending") {
        return Err(out::err(
            out::REFUSED,
            format!(
                "drive {} is {}, not locked: only a locked drive's files go to offline storage ({what})",
                f.drive, f.status
            ),
        ));
    }
    f.archive.as_ref().ok_or_else(|| {
        out::err(
            out::REFUSED,
            format!("drive {} is locked but not in the archive's index yet: the token server's next tick lists it", f.drive),
        )
    })
}

// ---- the review list -------------------------------------------------------------------------

/// Every unpaid drive (its period over) and every locked one, with its newest archive.
pub const REVIEW_SQL: &str = "select d.id, d.status, d.period_until, a.locked_at as a_locked_at, a.state as a_state, a.disk_label as a_disk_label, a.disk_path as a_disk_path, a.exported_at as a_exported_at, a.exported_by as a_exported_by, a.objects as a_objects, a.bytes as a_bytes, a.manifest_blake3 as a_manifest_blake3, a.verified_at as a_verified_at, a.released_at as a_released_at, a.mac as a_mac, a.proof_at as a_proof_at, a.proof_key as a_proof_key, a.restore_requested_at as a_restore_requested_at, a.restored_at as a_restored_at from drives d left join drive_archives a on a.drive = d.id and a.locked_at = (select max(x.locked_at) from drive_archives x where x.drive = d.id) where d.deleted_at is null and d.period_until is not null and (d.status in ('archived', 'restore_pending') or (d.status in ('active', 'read_only') and d.period_until < ?)) order by d.period_until";

/// The review list: every unpaid drive with its timeline, its archive and the next step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewDoc {
    pub drives: Vec<ReviewRow>,
    /// The offline copies to erase by hand: their owners closed the drives.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to_erase: Vec<OfflineCopy>,
    /// How the owners can be reached ([`CONTACT`]): the same for every drive.
    pub contact: String,
}

/// A copy on a disk in offline storage that has to be erased.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineCopy {
    pub drive: String,
    /// The disk's label and the folder on it.
    pub place: String,
}

/// One drive of the review list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewRow {
    pub drive: String,
    pub status: String,
    /// `grace` (writable, unpaid), `read_only`, `locked`, `restore_pending`.
    pub stage: String,
    /// Its timeline: paid until, read-only from, locked from (all as the contract counts).
    pub period_until: i64,
    pub read_only_at: i64,
    pub locks_at: i64,
    pub archive: Option<ArchiveRow>,
    /// What the operator does next, with its command when there is one.
    pub next: String,
    /// Something waits for the operator (an export, a check, a release, a restore).
    pub task: bool,
}

/// The stage, the next step and whether it is the operator's task, of a drive in `status` paid
/// until `period_until` with `archive`, at `now`. A locked drive's `locks_at` is its archive's.
pub fn review_row(
    drive: &str,
    status: &str,
    period_until: i64,
    archive: Option<ArchiveRow>,
    now: i64,
) -> ReviewRow {
    let read_only_at = period_until + azlin_proto::control::WRITABLE_GRACE_SECS;
    let locks_at = archive
        .as_ref()
        .map_or(period_until + azlin_proto::control::LOCK_AFTER_SECS, |a| {
            a.locked_at
        });
    let day = |t: i64| {
        azlin_proto::time::rfc3339(t)
            .chars()
            .take(10)
            .collect::<String>()
    };
    let (stage, next, task) = match (status, archive.as_ref()) {
        ("restore_pending", Some(a)) => (
            "restore_pending",
            format!(
                "TASK: its owner proved it and paid - bring its files back from disk {} ({}): azctl archive import {drive} --from {}",
                a.disk_label.as_deref().unwrap_or("?"),
                a.disk_path.as_deref().unwrap_or("?"),
                a.disk_path.as_deref().unwrap_or("<the archive folder>"),
            ),
            true,
        ),
        ("archived" | "restore_pending", None) => (
            "locked",
            "the token server's next tick lists it in the archive's index".to_string(),
            false,
        ),
        ("archived", Some(a)) if a.exported_at.is_none() => (
            "locked",
            format!("TASK: copy its files to an offline disk: azctl archive export {drive} --to <the disk's folder>"),
            true,
        ),
        ("archived", Some(a)) if a.verified_at.is_none() => (
            "locked",
            format!(
                "TASK: read the export on disk {} back: azctl archive verify {drive}",
                a.disk_label.as_deref().unwrap_or("?")
            ),
            true,
        ),
        ("archived", Some(a)) if a.released_at.is_none() => (
            "locked",
            format!(
                "TASK: the export on disk {} is verified - drop the live copy: azctl archive release-live {drive}",
                a.disk_label.as_deref().unwrap_or("?")
            ),
            true,
        ),
        ("archived", Some(a)) => (
            "locked",
            format!(
                "on disk {}, the one offline copy; nothing to do: its owner who proves it and pays gets it back",
                a.disk_label.as_deref().unwrap_or("?"),
            ),
            false,
        ),
        _ if now < read_only_at => (
            "grace",
            format!(
                "nothing to do: the app warns its owner; read-only from {}, locked from {}",
                day(read_only_at),
                day(locks_at)
            ),
            false,
        ),
        _ => (
            "read_only",
            format!(
                "nothing to do: the app warns its owner and copies its files to the computer; locked from {}",
                day(locks_at)
            ),
            false,
        ),
    };
    ReviewRow {
        drive: drive.to_string(),
        status: status.to_string(),
        stage: stage.to_string(),
        period_until,
        read_only_at,
        locks_at,
        archive,
        next,
        task,
    }
}

/// `azctl archive list`: the review list.
pub async fn review(ctl: &Ctl) -> anyhow::Result<ReviewDoc> {
    let t = now();
    // a database that lacks `drive_archives` (or a column of it) refuses and names the way out; the
    // list is never "no drive is locked" from a database that is not whole (X-AR3-N6, class A)
    let rows = ctl
        .client
        .query(REVIEW_SQL, args![t])
        .await
        .map_err(|e| super::schema::hint(e, "the drive archive tables are missing"))?;
    let drives = rows
        .iter()
        .map(|r| {
            let archive = r.opt_i64("a_locked_at").map(|_| archive_of(&r, "a_"));
            review_row(
                &r.str("id"),
                &r.str("status"),
                r.i64("period_until"),
                archive,
                t,
            )
        })
        .collect();
    let to_erase = azlin_token::close::offline_copies(&ctl.client)
        .await
        .map_err(|e| super::schema::hint(e, "the closings are missing"))?
        .into_iter()
        .map(|(drive, place)| OfflineCopy { drive, place })
        .collect();
    Ok(ReviewDoc {
        drives,
        to_erase,
        contact: CONTACT.to_string(),
    })
}

pub fn review_text(d: &ReviewDoc) -> String {
    let day = |t: i64| {
        azlin_proto::time::rfc3339(t)
            .chars()
            .take(10)
            .collect::<String>()
    };
    let tasks = d.drives.iter().filter(|r| r.task).count();
    let mut out = format!(
        "{} unpaid or locked drive(s), {tasks} task(s)\ncontact: {}\n",
        d.drives.len(),
        d.contact
    );
    for copy in &d.to_erase {
        out.push_str(&format!(
            "  {} closed by its owner\n    TASK: erase {} by hand, then azctl archive erased {}\n",
            copy.drive, copy.place, copy.drive
        ));
    }
    for r in &d.drives {
        out.push_str(&format!(
            "  {} [{}] paid until {}, read-only {}, locked {}\n    {}\n",
            r.drive,
            r.stage,
            day(r.period_until),
            day(r.read_only_at),
            day(r.locks_at),
            r.next
        ));
    }
    out
}

// ---- talking to the block ----------------------------------------------------------------------

/// The HTTP client of a transfer: long enough for the largest part a plan makes (an object of
/// 5 TiB: 525 MiB parts, [`super::fleet::part_plan`]) on a line of 100 KiB/s, the rate the old
/// limit of 600 s allowed a [`PART`].
fn http() -> reqwest::Client {
    let largest = PartPlan::s3(ByteSize::tib(5), PART).map_or(PART, |p| p.part);
    let limit = deadline_for(largest, Throughput::kib_per_sec(100), Secs::mins(1));
    azinit::util::http::build_client(limit.to_duration())
}

/// An operator's S3 client of the drive's bucket (the nodes serve a locked bucket to it alone),
/// made again when it is older than [`CREDS_FOR_SECS`].
struct LiveBucket<'a> {
    ctl: &'a Ctl,
    f: &'a Facts,
    perms: Perms,
    client: S3Client,
    made: i64,
}

impl<'a> LiveBucket<'a> {
    fn open(ctl: &'a Ctl, f: &'a Facts, perms: Perms) -> anyhow::Result<LiveBucket<'a>> {
        let client = Self::client(ctl, f, perms)?;
        Ok(LiveBucket {
            ctl,
            f,
            perms,
            client,
            made: now(),
        })
    }

    fn client(ctl: &Ctl, f: &Facts, perms: Perms) -> anyhow::Result<S3Client> {
        let master = ctl.token_master()?;
        let block = u32::try_from(f.block_id).unwrap_or(0);
        let c = ctl.issue_creds(&master, block, &f.bucket, &f.drive, perms, Some(operator()));
        Ok(S3Client::new(&f.endpoint, &f.bucket, &c))
    }

    fn get(&mut self) -> anyhow::Result<&S3Client> {
        if now() - self.made > CREDS_FOR_SECS {
            self.client = Self::client(self.ctl, self.f, self.perms)?;
            self.made = now();
        }
        Ok(&self.client)
    }
}

/// Every object of the bucket, as the node lists them.
async fn list_all(
    http: &reqwest::Client,
    b: &mut LiveBucket<'_>,
) -> anyhow::Result<Vec<ListedObject>> {
    let mut all = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let r = b
            .get()?
            .list_v2(now(), "", None, 1000, token.as_deref(), None);
        let (status, _, body) = send(http, r).await?;
        anyhow::ensure!(status == 200, "listing the bucket: HTTP {status}");
        let l = parse_list_v2(&String::from_utf8_lossy(&body));
        all.extend(l.contents);
        token = l.next_token.filter(|_| l.is_truncated);
        if token.is_none() {
            return Ok(all);
        }
    }
}

/// The keys of `drive`'s bucket as the nodes list them to the operator (the e2e of the archive
/// cycle: none after `release-live`, all after `import`).
pub async fn live_keys(ctl: &Ctl, drive: &str) -> anyhow::Result<Vec<String>> {
    let f = facts(ctl, drive).await?;
    let mut bucket = LiveBucket::open(ctl, &f, Perms::Ro)?;
    let listed = list_all(&http(), &mut bucket).await?;
    Ok(listed.into_iter().map(|o| o.key).collect())
}

/// Copies object `o` into `w` as the node serves it: whole, or in ranges of [`PART`] of this one
/// version (`If-Match`) for a big one. Its content type and the headers it keeps.
async fn download(
    http: &reqwest::Client,
    b: &mut LiveBucket<'_>,
    o: &ListedObject,
    w: &mut ObjectWriter,
) -> anyhow::Result<(String, Vec<(String, String)>)> {
    if ByteSize::new(o.size) <= PART {
        let (st, h, data) = send(http, b.get()?.get_object(now(), &o.key, None, vec![])).await?;
        anyhow::ensure!(st == 200, "{:?}: GET answered {st}", o.key);
        w.write(&data)?;
        return Ok(super::fleet::copied_headers(&h));
    }
    let (st, h, _) = send(http, b.get()?.head_object(now(), &o.key)).await?;
    anyhow::ensure!(st == 200, "{:?}: HEAD answered {st}", o.key);
    let version = header(&h, "etag").unwrap_or("").to_string();
    let mut off = 0u64;
    while off < o.size {
        // a big object is hundreds of ranges: the stop is seen at the next one
        crate::ctx::checkpoint()?;
        let end = off.saturating_add(PART.get()).min(o.size) - 1;
        let same = vec![("if-match".to_string(), version.clone())];
        let get = b
            .get()?
            .get_object(now(), &o.key, Some((off, Some(end))), same);
        let (gst, _, data) = send(http, get).await?;
        anyhow::ensure!(
            gst == 206 || gst == 200,
            "{:?}: range GET answered {gst}",
            o.key
        );
        anyhow::ensure!(
            data.len() as u64 == end - off + 1,
            "{:?}: a range of {} bytes came as {}",
            o.key,
            end - off + 1,
            data.len()
        );
        w.write(&data)?;
        off = end + 1;
    }
    Ok(super::fleet::copied_headers(&h))
}

/// Reads `len` bytes of `path` from `off`.
fn read_range(path: &Path, off: u64, len: u64) -> anyhow::Result<Vec<u8>> {
    use std::io::Seek;
    let mut f =
        std::fs::File::open(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    f.seek(std::io::SeekFrom::Start(off))?;
    let mut buf = vec![0u8; usize::try_from(len).unwrap_or(0)];
    f.read_exact(&mut buf)?;
    Ok(buf)
}

/// Writes object `o` back from its file at `path` with its headers: one PUT, or a multipart
/// upload of [`PART`]-sized parts for a big one (aborted when a part fails).
async fn upload(
    http: &reqwest::Client,
    b: &mut LiveBucket<'_>,
    o: &ManifestObject,
    path: &Path,
) -> anyhow::Result<()> {
    let mut extra = o.headers.clone();
    if ByteSize::new(o.size) <= PART {
        let data = read_range(path, 0, o.size)?;
        let put = b
            .get()?
            .put_object(now(), &o.key, data, &o.content_type, extra);
        let (st, _, body) = send(http, put).await?;
        anyhow::ensure!(
            st == 200,
            "{:?}: PUT answered {st}: {}",
            o.key,
            String::from_utf8_lossy(&body)
                .chars()
                .take(200)
                .collect::<String>()
        );
        return Ok(());
    }
    let plan = super::fleet::part_plan(&o.key, ByteSize::new(o.size), PART)?;
    if !o.content_type.is_empty() {
        extra.push(("content-type".into(), o.content_type.clone()));
    }
    let client = b.get()?.clone();
    let create = client.build(
        now(),
        "POST",
        client.object_path(&o.key),
        vec![("uploads".into(), String::new())],
        extra,
        vec![],
        "",
    );
    let (cst, _, body) = send(http, create).await?;
    anyhow::ensure!(
        cst == 200,
        "{:?}: CreateMultipartUpload answered {cst}",
        o.key
    );
    let text = String::from_utf8_lossy(&body).to_string();
    let upload_id = xml_text(&text, "UploadId")
        .map(String::from)
        .ok_or_else(|| anyhow::anyhow!("{:?}: no UploadId", o.key))?;
    let parts: anyhow::Result<Vec<(u32, String)>> = async {
        let mut parts = Vec::new();
        for i in 0..plan.parts {
            // a stop ends the upload here, and the failure arm below aborts the multipart upload
            crate::ctx::checkpoint()?;
            let Some((off, len)) = plan.range(i) else {
                break;
            };
            let n = i + 1;
            let data = read_range(path, off.get(), len.get())?;
            let put = b.get()?.upload_part(now(), &o.key, &upload_id, n, data);
            let (st, h, _) = send(http, put).await?;
            anyhow::ensure!(st == 200, "{:?}: part {n} answered {st}", o.key);
            parts.push((n, header(&h, "etag").unwrap_or("").to_string()));
        }
        Ok(parts)
    }
    .await;
    let parts = match parts {
        Ok(p) => p,
        Err(e) => {
            let _ = send(http, client.abort_multipart(now(), &o.key, &upload_id)).await;
            return Err(e);
        }
    };
    let done = b
        .get()?
        .complete_multipart(now(), &o.key, &upload_id, &parts, vec![]);
    let (st, _, _) = send(http, done).await?;
    anyhow::ensure!(
        st == 200,
        "{:?}: CompleteMultipartUpload answered {st}",
        o.key
    );
    Ok(())
}

/// Reads object `o` back from the bucket: whether its bytes are the ones the manifest names.
async fn read_back(
    http: &reqwest::Client,
    b: &mut LiveBucket<'_>,
    o: &ManifestObject,
) -> anyhow::Result<bool> {
    let mut hasher = blake3::Hasher::new();
    let mut size = 0u64;
    let mut off = 0u64;
    while off < o.size || (o.size == 0 && off == 0) {
        crate::ctx::checkpoint()?;
        let range =
            (o.size > 0).then(|| (off, Some(off.saturating_add(PART.get()).min(o.size) - 1)));
        let (st, _, data) = send(http, b.get()?.get_object(now(), &o.key, range, vec![])).await?;
        anyhow::ensure!(
            st == 200 || st == 206,
            "{:?}: reading back answered {st}",
            o.key
        );
        hasher.update(&data);
        size += data.len() as u64;
        if o.size == 0 || data.is_empty() {
            break;
        }
        off += data.len() as u64;
    }
    Ok(size == o.size && hasher.finalize().to_hex().to_string() == o.blake3)
}

/// The Ed25519 public keys of our token-master generations: those an archive's summary may be
/// signed by. They come out of the keychain, which keeps every generation; a key that stands only in
/// the database may be anybody's.
fn trusted_keys(ctl: &Ctl) -> anyhow::Result<Vec<String>> {
    let mut keys: Vec<String> = ctl
        .token_masters()?
        .iter()
        .map(MasterKey::public_b64)
        .collect();
    keys.sort();
    keys.dedup();
    Ok(keys)
}

// ---- the commands ----------------------------------------------------------------------------

/// `archive export <drive> --to <dir> [--label <disk>]`: a locked drive's files as stored into a
/// new folder on the offline disk (`<drive>-<day>`), with its manifest and signed summary; the
/// index records the disk, the folder and the day. Its live copy stays until `verify` and
/// `release-live`.
pub async fn export(
    ctl: &Ctl,
    drive: &str,
    to: &Path,
    label: Option<&str>,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let f = facts(ctl, drive).await?;
    let a = locked_archive(&f, "export")?.clone();
    if a.released_at.is_some() {
        let why = format!(
            "the live copy of drive {drive} was dropped already: its files are on disk {}",
            a.disk_label.as_deref().unwrap_or("?")
        );
        return Err(out::err(out::REFUSED, why));
    }
    let label = label
        .map(str::to_string)
        .or_else(|| disk_label_of(to))
        .ok_or_else(|| {
            out::err(
                out::USAGE,
                "--label <the disk's name>: the path does not say which disk it is",
            )
        })?;
    let t = now();
    let root = to.join(archive_dir_name(drive, t));
    // an entry of any kind, a link or a path that cannot be looked at included: "never written over" is
    // not decided on a stat that failed (ARCH30-3)
    if super::look::entry(&root)? {
        let why = format!(
            "{} exists: an archive is never written over",
            root.display()
        );
        return Err(out::err(out::REFUSED, why));
    }
    let mut action = Action::new(
        "archive export",
        dry_run,
        format!(
            "Copy the files of locked drive {drive} to disk {label} ({})",
            root.display()
        ),
    );
    action.steps.push(
        "every object as the nodes hold it - encrypted and compressed by the app; never opened - one file per object, read with an operator's credential".into(),
    );
    action.steps.push("manifest.json (each object's key, size, headers, BLAKE3), summary.json signed by the token master, control.json, README.txt".into());
    action.steps.push(format!(
        "the archive's index: disk {label}, {}, today; the one offline copy, with no date: nothing deletes it on its own",
        root.display(),
    ));
    action
        .steps
        .push(format!("next: azctl archive verify {drive}"));
    action.details = json!({"drive": drive, "bucket": f.bucket, "disk_label": label, "path": root.display().to_string()});
    if dry_run {
        return Ok(action);
    }
    anyhow::ensure!(
        config::confirm(&format!("export drive {drive} to {}?", root.display()), yes)?,
        "cancelled"
    );
    if !f.bucket_locked {
        action.warnings.push(
            "the bucket row is not locked yet (the token server's next tick locks it): the owner's devices could still read it meanwhile, nothing could change it".into(),
        );
    }
    std::fs::create_dir_all(&root)?;
    let http = http();
    let mut bucket = LiveBucket::open(ctl, &f, Perms::Ro)?;
    let listed = list_all(&http, &mut bucket).await?;
    let mut objects = Vec::with_capacity(listed.len());
    // what a stop leaves: a folder with the files copied so far and no manifest, which no command
    // takes for an archive and which `export` never writes over
    let left = || {
        format!(
            "archive export of drive {drive} stopped: {} holds the files copied so far and no manifest; delete it before exporting again",
            root.display()
        )
    };
    for (i, o) in listed.iter().enumerate() {
        // between two objects: the files of a locked drive take hours to copy
        crate::ctx::checkpoint().map_err(|e| noting_a_stop(e, left))?;
        let n = i as u64 + 1;
        let mut w = ObjectWriter::create(&root, n)?;
        let (content_type, headers) = download(&http, &mut bucket, o, &mut w)
            .await
            .map_err(|e| noting_a_stop(e, left))?;
        let (size, blake3) = w.finish()?;
        anyhow::ensure!(
            size == o.size,
            "{:?}: {size} bytes came, the listing said {}",
            o.key,
            o.size
        );
        objects.push(ManifestObject {
            n,
            key: o.key.clone(),
            size,
            blake3,
            etag: o.etag.clone(),
            last_modified: o.last_modified.clone(),
            content_type,
            headers,
        });
        if n.is_multiple_of(1000) {
            say!("  {n} of {} objects", listed.len());
        }
    }
    let by = operator();
    let manifest = Manifest {
        format: FORMAT.to_string(),
        drive: f.drive.clone(),
        bucket: f.bucket.clone(),
        block_id: f.block_id,
        locked_at: a.locked_at,
        exported_at: t,
        exported_by: by.clone(),
        objects,
    };
    let master = ctl.token_master()?;
    let summary = finish_archive(&root, &manifest, &control_doc(&f, &a), &master)?;
    let day = azlin_proto::time::day_start(t);
    let path = root.display().to_string();
    let detail = format!(
        "{} objects, {} bytes to disk {label} ({path}); manifest {}",
        summary.objects, summary.bytes, summary.manifest_blake3
    );
    record_export(
        ctl,
        drive,
        UnixSecs::new(a.locked_at),
        &ExportRecord {
            label: &label,
            path: &path,
            day,
            by: &by,
            summary: &summary,
            at: UnixSecs::new(t),
            detail: &detail,
        },
    )
    .await?;
    ctl.log_done("ctl", "archive-export", Some(drive)).await;
    action.finish(json!({
        "objects": summary.objects,
        "bytes": summary.bytes,
        "manifest_blake3": summary.manifest_blake3,
        "path": path,
        "disk_label": label,
    }));
    Ok(action)
}

/// What `archive export` records about the copy it made.
struct ExportRecord<'a> {
    label: &'a str,
    path: &'a str,
    day: i64,
    by: &'a str,
    summary: &'a Summary,
    at: UnixSecs<OperatorClock>,
    detail: &'a str,
}

/// The export's index row and its line in the drive's log, in ONE transaction (REVIEW28 X-AR1-14,
/// X-DELTA-MONEY-APPS-11): written as two statements, a run that ended between them left the
/// index naming a copy whose log line was missing, and the log line is what `incident drive` and
/// the review read. An archive row that is not there any more (or whose `locked_at` moved) writes
/// nothing: it is refused, not logged as done.
async fn record_export(
    ctl: &Ctl,
    drive: &str,
    locked_at: UnixSecs,
    e: &ExportRecord<'_>,
) -> anyhow::Result<()> {
    let mut tx = Tx::new();
    tx.cas(
        azlin_proto::hrana::Stmt::new(
            "update drive_archives set disk_label = ?, disk_path = ?, exported_at = ?, exported_by = ?, objects = ?, bytes = ?, manifest_blake3 = ?, verified_at = null, mac = null where drive = ? and locked_at = ?",
            args![
                e.label,
                e.path,
                e.day,
                e.by,
                i64::try_from(e.summary.objects).unwrap_or(i64::MAX),
                i64::try_from(e.summary.bytes).unwrap_or(i64::MAX),
                e.summary.manifest_blake3.clone(),
                drive,
                locked_at.get()
            ],
        ),
        "the archive row of the drive changed meanwhile",
    );
    tx.push(azlin_proto::private::stmts::lockdown_log(
        drive,
        e.at.get(),
        "archive_exported",
        e.by,
        Some(e.detail),
    ));
    commit_record(ctl, drive, &tx).await
}

/// What `archive verify` records about the copy it read back whole.
struct VerifiedRecord<'a> {
    path: &'a str,
    day: i64,
    mac: &'a str,
    manifest_blake3: &'a str,
    by: &'a str,
    at: UnixSecs<OperatorClock>,
    detail: &'a str,
}

/// The verification (the index row's MAC over what was read back) and its log line, in ONE
/// transaction, and only while the row still names the manifest that was read.
async fn record_verified(
    ctl: &Ctl,
    drive: &str,
    locked_at: UnixSecs,
    v: &VerifiedRecord<'_>,
) -> anyhow::Result<()> {
    let mut tx = Tx::new();
    tx.cas(
        azlin_proto::hrana::Stmt::new(
            "update drive_archives set disk_path = ?, verified_at = ?, mac = ? where drive = ? and locked_at = ? and manifest_blake3 = ?",
            args![v.path, v.day, v.mac, drive, locked_at.get(), v.manifest_blake3],
        ),
        "the archive row of the drive changed meanwhile",
    );
    tx.push(azlin_proto::private::stmts::lockdown_log(
        drive,
        v.at.get(),
        "archive_verified",
        v.by,
        Some(v.detail),
    ));
    commit_record(ctl, drive, &tx).await
}

async fn commit_record(ctl: &Ctl, drive: &str, tx: &Tx) -> anyhow::Result<()> {
    match ctl.client.commit(tx).await {
        Ok(_) => Ok(()),
        Err(TxError::Refused(why)) => Err(out::err(
            out::REFUSED,
            format!("drive {drive}: {why}; nothing was written, run it again"),
        )),
        Err(TxError::Failed(e)) => Err(e.into()),
    }
}

/// `archive verify <drive> [--from <dir>]`: the archive read back - the summary's signature by
/// one of our generations, the manifest the summary names, every object's bytes - and, while
/// the live copy is there, that it holds nothing the archive lacks. The index row is unverified
/// first; whole, it gets a token master's MAC over what was checked: the one thing `release-live`
/// drops a live copy with, so only the latest verify's pass counts.
pub async fn verify(ctl: &Ctl, drive: &str, from: Option<&Path>) -> anyhow::Result<Action> {
    let f = facts(ctl, drive).await?;
    let a = locked_archive(&f, "verify")?.clone();
    let root: PathBuf = match (from, a.disk_path.as_deref()) {
        (Some(p), _) => p.to_path_buf(),
        (None, Some(p)) => PathBuf::from(p),
        (None, None) => {
            let why =
                format!("drive {drive} has no export: `azctl archive export {drive} --to <dir>`");
            return Err(out::err(out::REFUSED, why));
        }
    };
    let mut action = Action::new(
        "archive verify",
        false,
        format!(
            "Read the archive of drive {drive} at {} back",
            root.display()
        ),
    );
    // TESTREVIEW27 (e2e_archive.rs:215): the latest verify decides. The row is unverified before
    // anything is read, so a verify that fails, is refused or stops half way leaves no earlier
    // pass behind for `release-live` to drop the live copy on; only a whole read-back MACs it
    // again.
    unverify(ctl, drive, a.locked_at).await?;
    let trusted = trusted_keys(ctl)?;
    let checked = check_archive(&root, &trusted);
    // a stop is no failed read-back: the drive's log says nothing, the row is unverified already
    // and stays so, and the typed stop goes to the caller
    if checked == Err(NotChecked::Stopped) {
        return Err(noting_a_stop(
            anyhow::Error::new(crate::ctx::Cancelled),
            || {
                format!("archive verify of drive {drive} stopped: its row stays unverified, run it again")
            },
        ));
    }
    let mut problems = match &checked {
        Ok(_) => Vec::new(),
        Err(p) => p.problems().to_vec(),
    };
    if let Ok(c) = &checked {
        if !c.from_the_medium {
            action.warnings.push(
                "this read-back went through the operating system's file cache on this computer: it proves what was written, not that the offline disk holds it. Verify again after the disk was unplugged and plugged in".to_string(),
            );
        }
        if c.manifest.drive != f.drive || c.manifest.bucket != f.bucket {
            problems.push(format!(
                "the archive is drive {}'s, not {drive}'s",
                c.manifest.drive
            ));
        }
        if a.manifest_blake3.as_deref() != Some(c.summary.manifest_blake3.as_str()) {
            problems
                .push("the archive is not the export the index names (another manifest)".into());
        }
        if c.manifest.locked_at != a.locked_at {
            problems.push("the archive is of another lock of this drive".into());
        }
        if a.released_at.is_none() {
            let http = http();
            let mut bucket = LiveBucket::open(ctl, &f, Perms::Ro)?;
            let live = list_all(&http, &mut bucket).await?;
            problems.extend(missing_from_archive(&c.manifest, &live));
        }
    }
    if !problems.is_empty() {
        let shown: Vec<&String> = problems.iter().take(50).collect();
        let mut why = format!(
            "the archive of drive {drive} at {} is not whole ({} problem(s)): {shown:?}",
            root.display(),
            problems.len()
        );
        // the drive's log says the copy failed its read-back; the row is unverified already
        let detail = format!(
            "{} problem(s) reading the archive on disk {} ({}) back; release-live waits for a verify that passes",
            problems.len(),
            a.disk_label.as_deref().unwrap_or("?"),
            root.display()
        );
        let line = azlin_proto::private::stmts::lockdown_log(
            drive,
            now(),
            "archive_verify_failed",
            &operator(),
            Some(&detail),
        );
        let logged = ctl.client.execute(&line.sql, line.args).await;
        if let Err(e) = logged {
            why.push_str(&format!(
                " (the drive's log line of it was not written: {e:#})"
            ));
        }
        return Err(out::err(out::FAILED, why));
    }
    let Ok(c) = checked else {
        return Err(out::err(out::FAILED, "the archive did not read back"));
    };
    let t = now();
    let day = azlin_proto::time::day_start(t);
    let label = a.disk_label.clone().unwrap_or_default();
    let path = root.display().to_string();
    let objects = i64::try_from(c.summary.objects).unwrap_or(i64::MAX);
    let bytes = i64::try_from(c.summary.bytes).unwrap_or(i64::MAX);
    let master = ctl.token_master()?;
    let msg = export_msg(
        drive,
        a.locked_at,
        &label,
        &path,
        &c.summary.manifest_blake3,
        objects,
        bytes,
        day,
    );
    let mac = rowsig::row_mac(&master, &msg);
    let by = operator();
    let detail =
        format!("{objects} objects, {bytes} bytes on disk {label} ({path}) read back whole");
    record_verified(
        ctl,
        drive,
        UnixSecs::new(a.locked_at),
        &VerifiedRecord {
            path: &path,
            day,
            mac: &mac,
            manifest_blake3: &c.summary.manifest_blake3,
            by: &by,
            at: UnixSecs::new(t),
            detail: &detail,
        },
    )
    .await?;
    ctl.log_done("ctl", "archive-verify", Some(drive)).await;
    if a.released_at.is_none() {
        action
            .steps
            .push(format!("next: azctl archive release-live {drive}"));
    }
    action.finish(json!({"objects": objects, "bytes": bytes, "manifest_blake3": c.summary.manifest_blake3, "path": path}));
    Ok(action)
}

/// `archive release-live <drive>`: drops the live copy of a locked drive whose export was read
/// back whole ([`VerifiedExport`]) - a move to the offline disk, not a deletion: the signed knob
/// the block's leader needs, its purge through Raft, the knob removed, and the index and the
/// drive's log saying where the files are now.
pub async fn release_live(
    ops: &super::ops::Ops,
    drive: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    release_live_at(
        ops,
        drive,
        yes,
        dry_run,
        UnixSecs::<OperatorClock>::new(now()),
    )
    .await
}

/// `archive erased <drive>`: the operator erased the offline copy of a drive that its owner closed. Nothing on the disk is
/// touched or looked at; what is written is that a person did it.
pub async fn erased(ctl: &Ctl, drive: &str, yes: bool, dry_run: bool) -> anyhow::Result<Action> {
    let copies = azlin_token::close::offline_copies(&ctl.client).await?;
    let Some((_, place)) = copies.into_iter().find(|(d, _)| d == drive) else {
        let why = format!("no closing of drive {drive} waits for an offline copy to be erased");
        return Err(out::err(out::NOT_FOUND, why));
    };
    let mut action = Action::destructive(
        "archive erased",
        dry_run,
        format!("The offline copy of drive {drive} ({place}) is erased: the closing is at its end"),
        Targets::one(Target::own(
            TargetKind::Drive,
            format!("the record of where the offline copy of drive {drive} was ({place})"),
        )),
    );
    action.steps.push(format!(
        "write that {place} was erased, and forget where it was"
    ));
    if dry_run {
        return Ok(action);
    }
    let question =
        format!("Is the copy of drive {drive} on {place} erased, and every copy of that disk?");
    anyhow::ensure!(super::config::confirm(&question, yes)?, "cancelled");
    let masters = ctl.token_masters()?;
    if !azlin_token::close::offline_erased(
        &ctl.client,
        &masters,
        drive,
        azlin_proto::units::UnixSecs::new(now()),
    )
    .await?
    {
        let why = format!("the closing of drive {drive} changed meanwhile: `azctl archive list`");
        return Err(out::err(out::REFUSED, why));
    }
    ctl.log_done("ctl", "archive-erased", Some(drive)).await;
    action.finish(serde_json::json!({ "drive": drive }));
    Ok(action)
}

/// Whether a read-back made at `verified_at` may still be dropped on at `at` (B4-16): the
/// verification is of the offline disk as it was then, and a disk that was moved since may be
/// damaged, with the live copy and the off-site copy gone for good once the purge has run. Not
/// older than [`azlin_proto::control::ARCHIVE_VERIFY_MAX_AGE`], and not stamped further ahead of
/// this computer's clock than the tolerance the node applies too.
pub(crate) fn verification_current(
    drive: &str,
    verified: UnixSecs<OperatorClock>,
    at: UnixSecs<OperatorClock>,
) -> Result<(), String> {
    use azlin_proto::control::{ARCHIVE_STAMP_AHEAD_MAX, ARCHIVE_VERIFY_MAX_AGE};
    match at.since(verified) {
        Some(age) if age > ARCHIVE_VERIFY_MAX_AGE => Err(format!(
            "the archive of drive {drive} was read back on {}, more than {} hours ago: `azctl archive verify {drive}` again, then `release-live`",
            azlin_proto::time::rfc3339(verified.get()),
            ARCHIVE_VERIFY_MAX_AGE.to_i64() / 3_600
        )),
        Some(_) => Ok(()),
        None if verified.distance(at) > ARCHIVE_STAMP_AHEAD_MAX => Err(format!(
            "the archive of drive {drive} says it was read back at {}, which is ahead of this computer's clock: `azctl archive verify {drive}` again once the clock is right",
            azlin_proto::time::rfc3339(verified.get())
        )),
        None => Ok(()),
    }
}

/// [`release_live`] at the time `at` (the age of the verification is judged against it).
pub async fn release_live_at(
    ops: &super::ops::Ops,
    drive: &str,
    yes: bool,
    dry_run: bool,
    at: UnixSecs<OperatorClock>,
) -> anyhow::Result<Action> {
    let ctl = &ops.ctl;
    let f = facts(ctl, drive).await?;
    let a = locked_archive(&f, "release-live")?.clone();
    if f.status != "archived" || a.state != "locked" {
        let why = format!(
            "drive {drive} is {} ({}): its files stay live",
            f.status, a.state
        );
        return Err(out::err(out::REFUSED, why));
    }
    // a drop claimed by a run that stopped before it was done may be finished; a done one not
    let claimed = a.released_at.is_some();
    if claimed && release_logged(ctl, drive, a.locked_at).await? {
        return Err(out::err(
            out::REFUSED,
            format!("the live copy of drive {drive} was dropped already"),
        ));
    }
    let masters = ctl.token_masters()?;
    let moved = VerifiedExport::of(drive, &a, &masters).map_err(|e| out::err(out::REFUSED, e))?;
    verification_current(drive, moved.verified_at, at).map_err(|e| out::err(out::REFUSED, e))?;
    if !f.bucket_locked {
        let why = format!(
            "the bucket of drive {drive} is not locked: the token server's next tick locks it"
        );
        return Err(out::err(out::REFUSED, why));
    }
    let day = |t: i64| {
        azlin_proto::time::rfc3339(t)
            .chars()
            .take(10)
            .collect::<String>()
    };
    let mut action = Action::destructive(
        "archive release-live",
        dry_run,
        format!(
            "Move drive {drive} to offline storage: drop its live copy, its {} objects are on disk {}",
            moved.objects, moved.disk_label
        ),
        Targets::one(Target::own(
            TargetKind::Drive,
            format!(
                "the live copy of drive {drive}: dropped after the verified export on disk {}",
                moved.disk_label
            ),
        )),
    );
    action.steps.push(format!(
        "the archive on disk {} ({}) holds every object, read back on {} against manifest {}",
        moved.disk_label,
        moved.disk_path,
        day(moved.verified_at.get()),
        moved.manifest_blake3
    ));
    action.steps.push(format!(
        "the signed knob {} lets the block's leader purge the live copy through Raft until {} (48 hours after the read-back; a node refuses it after); then it is removed",
        azlin_proto::control::bucket_archive_key(&f.bucket),
        azlin_proto::time::rfc3339(
            moved
                .verified_at
                .plus(azlin_proto::control::ARCHIVE_VERIFY_MAX_AGE)
                .get()
        )
    ));
    action.steps.push(
        "the drive stays locked; its files come back with `azctl archive import` once its owner proves it and pays".into(),
    );
    action.details = serde_json::to_value(&moved).unwrap_or_default();
    if dry_run {
        return Ok(action);
    }
    let question = format!(
        "drop the live copy of drive {drive}? Its files stay only on disk {}",
        moved.disk_label
    );
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    if !claimed {
        let mac = a.mac.as_deref().unwrap_or_default();
        claim_release(
            ctl,
            drive,
            a.locked_at,
            (moved.verified_at.get(), mac),
            now(),
        )
        .await?;
    }
    let key = azlin_proto::control::bucket_archive_key(&f.bucket);
    let value =
        azlin_proto::control::bucket_archive_value(moved.verified_at.get(), &moved.manifest_blake3);
    ctl.node_config_set(&key, &value).await?;
    // the nodes poll the knob; the leader takes it at its next poll
    let mut last = String::from("no node in the block");
    let mut purged = None;
    for _ in 0..12 {
        for n in ctl.nodes(Some(f.block_id)).await? {
            let body = json!({ "bucket": f.bucket });
            match super::sites::admin_post(ops, &n, "/admin/purge-archived", body).await {
                Ok(text) => {
                    purged = Some(text);
                    break;
                }
                // a follower answers 503 "not the leader", a node without the knob yet 409
                Err(e) => last = format!("{e:#}"),
            }
        }
        if purged.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    ctl.client
        .execute("delete from node_config where key = ?", args![key.clone()])
        .await?;
    let Some(text) = purged else {
        // the claim stays (K2-21): whether a node dropped part of the copy before its answer was
        // lost is unknown, so its owner's restore goes through `archive import` either way, never
        // a live copy that may be gone
        let why = format!("no node of the block said it dropped the live copy of drive {drive} ({last}); the knob is removed. The archive row says the files are offline now, so its owner's restore waits for `azctl archive import`; run release-live again to drop the copy");
        return Err(out::err(out::FAILED, why));
    };
    let t = now();
    let by = operator();
    let detail = format!(
        "moved to offline storage: disk {}, {}, exported and read back {}; the live copy dropped ({})",
        moved.disk_label,
        moved.disk_path,
        day(moved.verified_at.get()),
        text.trim()
    );
    // the archive row says so since the claim; the log line marks the drop done
    // the marker is written AFTER the purge it vouches for (the claim before it is the intent)
    let line =
        azlin_proto::private::stmts::lockdown_log(drive, t, "archive_released", &by, Some(&detail));
    ctl.client.execute(&line.sql, line.args).await?;
    ctl.log_done("ctl", "archive-release-live", Some(drive))
        .await;
    action.finish(json!({"released": true, "node": text.trim()}));
    Ok(action)
}

/// The claim of a live copy's drop (ARCH27 K2-21), before anything is dropped: the archive row's
/// `released_at`, written only while the drive is still locked (`archived`) and no drop was
/// claimed. A restore of its owner that came first (the drive is open again, its files live)
/// refuses it; one that comes after sees the files are offline and waits for `archive import`,
/// never opening a drive whose live copy is going.
///
/// `verified` is the verify (its day and MAC) the run read: the claim holds only while it is still
/// the row's latest, so a verify that started since (it unverifies the row first) or failed
/// refuses the drop.
async fn claim_release(
    ctl: &Ctl,
    drive: &str,
    locked_at: i64,
    verified: (i64, &str),
    t: i64,
) -> anyhow::Result<()> {
    use azlin_proto::hrana::{Check, Stmt, Tx, TxError};
    let mut tx = Tx::new();
    tx.push(Stmt::new(
        "update drive_archives set released_at = ? where drive = ? and locked_at = ? and released_at is null",
        args![azlin_proto::time::day_start(t), drive, locked_at],
    ))
    .check(Check::Changed(1), "its drop was claimed by another run")
    .check(
        Check::Exists(
            "select 1 from drives where id = ? and status = 'archived'".into(),
            args![drive],
        ),
        "its owner got it back meanwhile",
    )
    .check(
        Check::Exists(
            "select 1 from drive_archives where drive = ? and locked_at = ? and verified_at = ? and mac = ?".into(),
            args![drive, locked_at, verified.0, verified.1],
        ),
        "the verify it read is no longer the latest (another verify ran or failed since)",
    );
    match ctl.client.commit(&tx).await {
        Ok(_) => Ok(()),
        Err(TxError::Refused(why)) => Err(out::err(
            out::REFUSED,
            format!("drive {drive}: {why}; its files stay live"),
        )),
        Err(TxError::Failed(e)) => Err(e.into()),
    }
}

/// The archive row of `drive`'s lock at `locked_at` unverified: what a verify does before it reads
/// anything, so only the latest verify's pass drops a live copy (TESTREVIEW27).
async fn unverify(ctl: &Ctl, drive: &str, locked_at: i64) -> anyhow::Result<()> {
    ctl.client
        .execute(
            "update drive_archives set verified_at = null, mac = null where drive = ? and locked_at = ?",
            args![drive, locked_at],
        )
        .await?;
    Ok(())
}

/// Whether the drop of drive `drive`'s live copy since its lock at `locked_at` was done (its log
/// line), not only claimed.
async fn release_logged(ctl: &Ctl, drive: &str, locked_at: i64) -> anyhow::Result<bool> {
    let sql =
        "select 1 from lockdown_log where drive = ? and action = 'archive_released' and at >= ?";
    let found = ctl.client.query(sql, args![drive, locked_at]).await?;
    Ok(!found.is_empty())
}

/// `archive import <drive> --from <dir>`: brings a locked drive's files back once its owner
/// proved the drive is theirs and paid (`restore_pending`): the archive checked first, every
/// object written with its headers and read back against its BLAKE3, then the drive opened
/// (the days paid beyond the lock start now), its clients told it is a restore, and the index and
/// the drive's log saying so. The archive on the disk stays as it is.
pub async fn import(
    ctl: &Ctl,
    drive: &str,
    from: &Path,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let f = facts(ctl, drive).await?;
    let a = locked_archive(&f, "import")?.clone();
    if f.status != "restore_pending" {
        let why = format!(
            "drive {drive} is {}: its files come back once its owner proved it is theirs and paid (restore_pending)",
            f.status
        );
        return Err(out::err(out::REFUSED, why));
    }
    let trusted = trusted_keys(ctl)?;
    let c = check_archive(from, &trusted).map_err(|not| match not {
        NotChecked::Stopped => noting_a_stop(anyhow::Error::new(crate::ctx::Cancelled), || {
            format!("archive import of drive {drive} stopped while it read the archive: nothing was written")
        }),
        NotChecked::Problems(p) => {
            let shown: Vec<&String> = p.iter().take(50).collect();
            out::err(
                out::FAILED,
                format!("the archive at {} is not whole: {shown:?}", from.display()),
            )
        }
    })?;
    if c.manifest.drive != f.drive
        || c.manifest.bucket != f.bucket
        || c.manifest.locked_at != a.locked_at
    {
        let why = format!(
            "the archive at {} is not this lock of drive {drive}",
            from.display()
        );
        return Err(out::err(out::REFUSED, why));
    }
    let mut action = Action::new(
        "archive import",
        dry_run,
        format!(
            "Bring the {} objects of drive {drive} back from {}",
            c.manifest.objects.len(),
            from.display()
        ),
    );
    action.steps.push("every object written back with its headers through an operator's credential, then read back against its BLAKE3".into());
    action.steps.push("the drive opens: its bucket unlocked (signed), the days paid beyond the lock starting now, its devices told it was restored".into());
    action
        .steps
        .push("the archive on the disk stays as it is".into());
    if dry_run {
        return Ok(action);
    }
    anyhow::ensure!(
        config::confirm(
            &format!("bring drive {drive} back from {}?", from.display()),
            yes
        )?,
        "cancelled"
    );
    let http = http();
    let mut bucket = LiveBucket::open(ctl, &f, Perms::Rw)?;
    // what a stop leaves: the drive stays locked, the files written stay, and the next import
    // writes them again (a write of an object is idempotent)
    let left = || {
        format!(
            "archive import of drive {drive} stopped: the drive stays locked and the files written stay; run the import again"
        )
    };
    for o in &c.manifest.objects {
        // between two objects: the files of a locked drive take hours to write
        crate::ctx::checkpoint().map_err(|e| noting_a_stop(e, left))?;
        upload(&http, &mut bucket, o, &from.join(object_file(o.n)))
            .await
            .map_err(|e| noting_a_stop(e, left))?;
        if o.n % 1000 == 0 {
            say!("  {} of {} objects written", o.n, c.manifest.objects.len());
        }
    }
    let mut wrong = Vec::new();
    for o in &c.manifest.objects {
        crate::ctx::checkpoint().map_err(|e| noting_a_stop(e, left))?;
        if !read_back(&http, &mut bucket, o)
            .await
            .map_err(|e| noting_a_stop(e, left))?
        {
            wrong.push(o.key.clone());
        }
    }
    if !wrong.is_empty() {
        let shown: Vec<&String> = wrong.iter().take(50).collect();
        let why = format!(
            "{} object(s) did not read back as archived: {shown:?}; the drive stays locked, run the import again",
            wrong.len()
        );
        return Err(out::err(out::FAILED, why));
    }
    let held = ctl.token_masters()?;
    let keys = ctl.signer().await?;
    let t = now();
    let by = operator();
    let it = azlin_token::archive::Reopen {
        drive,
        bucket: &f.bucket,
        period_until: f.period_until.unwrap_or(0),
        pay_through: azlin_proto::control::pay_through(a.locked_at),
        locked_at: a.locked_at,
        // brought back and read back by this import
        live: false,
    };
    // the open is read against the same requirement as the facts it follows (X-DELTA-MONEY11-4)
    let macs = ctl.drive_macs(&held)?;
    let opened =
        azlin_token::archive::reopen(&ctl.client, &ctl.client, keys.signer(), macs, &it, &by, t)
            .await?;
    if !opened {
        return Err(out::err(
            out::FAILED,
            format!("drive {drive} changed meanwhile (a payment?): run the import again, its files are written"),
        ));
    }
    // its devices take what they find as this restore, not as a rollback
    azlin_proto::announce::announce(
        &ctl.client,
        &keys.master,
        &f.bucket,
        azlin_proto::announce::KIND_OFFSITE,
        Some(a.locked_at),
        "",
        "ctl",
        t,
    )
    .await?;
    let key = azlin_proto::control::bucket_archive_key(&f.bucket);
    ctl.client
        .execute("delete from node_config where key = ?", args![key])
        .await?;
    let detail = format!(
        "{} objects back from {} and read back whole",
        c.manifest.objects.len(),
        from.display()
    );
    let line =
        azlin_proto::private::stmts::lockdown_log(drive, t, "archive_imported", &by, Some(&detail));
    ctl.client.execute(&line.sql, line.args).await?;
    ctl.log_done("ctl", "archive-import", Some(drive)).await;
    action.finish(json!({"objects": c.manifest.objects.len(), "opened": true}));
    Ok(action)
}

#[cfg(test)]
#[path = "archive_tests.rs"]
mod tests;
