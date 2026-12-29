//! The signed record of a program of AzCI that goes to a node over ssh (`azci node add`, `azci node update`).
//!
//! The release key signs one short text, with the signer and the domain of the pool list and the tools list (`azlin-install-manifest
//! v1`, suite 3). Its first line is the label `azlin-azci-program 1`, which is part of the signed bytes: a pool list or a tools list
//! is read as the kind it is.
//!
//! ```text
//! azlin-azci-program 1
//! os linux
//! arch x86_64
//! bytes 18432000
//! sha384 <96 hex digits>
//! ```
//!
//! The text stands beside the program as `FILE.release` and its detached signature as `FILE.release.sig`. A program goes to a node
//! when the signature verifies under the release key of this build and the text is the text of this very file: its system, its
//! processor, its size and its sha384. A build that holds zero release keys (`AZCI_RELEASE_PUBLIC_KEY` at compile time) sends zero
//! programs.

use std::{
    fs,
    path::{Path, PathBuf},
};

use azul_crypto::sig::VerifyKeys;

use crate::{cache_trust, update::Program};

/// The first line of the text, and the label of this kind of record.
pub const FIRST_LINE: &str = "azlin-azci-program 1";
/// A record of five short lines is under this size; the file of its signature is read up to the cap of every release signature.
const MOST_RECORD_BYTES: usize = 1024;

/// The text that the release key signs for `program`.
pub fn text_of(program: &Program) -> String {
    format!("{FIRST_LINE}\nos {}\narch {}\nbytes {}\nsha384 {}\n", program.os, program.arch, program.bytes, program.sha384)
}

/// The files beside a program: the record and its signature.
pub fn files_of(program: &Path) -> (PathBuf, PathBuf) {
    let mut record = program.as_os_str().to_os_string();
    record.push(".release");
    let mut signature = record.clone();
    signature.push(".sig");
    (PathBuf::from(record), PathBuf::from(signature))
}

/// Checks a record against the release key and then against `program`: the label first, then the signature, then every line. A
/// record that verified and says something else than the file is another file's record.
pub fn verify(text: &[u8], signature: &[u8], release: &VerifyKeys, program: &Program) -> Result<(), String> {
    let first = text.split(|b| *b == b'\n').next().unwrap_or(&[]);
    if first != FIRST_LINE.as_bytes() {
        let shown: String = String::from_utf8_lossy(first).chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(60).collect();
        return Err(format!("the first line of the program record is `{shown}`, and `{FIRST_LINE}` belongs there"));
    }
    cache_trust::verify_release_text("program record", text, signature, release, MOST_RECORD_BYTES)?;
    let made = text_of(program);
    if text == made.as_bytes() {
        return Ok(());
    }
    let signed = String::from_utf8_lossy(text);
    for (have, want) in signed.lines().zip(made.lines()) {
        if have != want {
            return Err(format!("{}: the signed record says `{have}` and the file has `{want}`", program.file.display()));
        }
    }
    Err(format!("{}: the signed record has another number of lines than a record of this file", program.file.display()))
}

/// Reads a file of a record: a regular file of at most `most` bytes.
fn read_part(file: &Path, what: &str, most: usize) -> Result<Vec<u8>, String> {
    let meta = fs::metadata(file).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("{}: the {what} of this program is missing; the release key signs a text of the lines os, arch, bytes and sha384 of the file", file.display())
        } else {
            crate::fsio::io_error(file, &e)
        }
    })?;
    if !meta.is_file() || meta.len() > most as u64 {
        return Err(format!("{}: the {what} is a regular file of at most {most} bytes", file.display()));
    }
    fs::read(file).map_err(|e| crate::fsio::io_error(file, &e))
}

/// The sha384 that the signed record beside `program` names, when the release key signed it. The program itself is not read.
pub fn sha384_in(program: &Path, release: &VerifyKeys) -> Option<String> {
    let (record, signature) = files_of(program);
    let text = read_part(&record, "signed record", MOST_RECORD_BYTES).ok()?;
    let sig = read_part(&signature, "signature of the record", cache_trust::MOST_SIG_BYTES).ok()?;
    cache_trust::verify_release_text("program record", &text, &sig, release, MOST_RECORD_BYTES).ok()?;
    let text = String::from_utf8(text).ok()?;
    let digest = text.strip_prefix(FIRST_LINE)?.lines().find_map(|line| line.strip_prefix("sha384 "))?;
    (digest.len() == 96 && digest.bytes().all(|b| b.is_ascii_hexdigit())).then(|| digest.to_ascii_lowercase())
}

/// [`check`] with the release key named: a key that is an error ends the check with that error. A program of a release that was fetched
/// (`program_source`) has the signed manifest of the release beside it in place of a record of its own.
pub fn check_with(program: &Program, release: Result<VerifyKeys, String>) -> Result<(), String> {
    check_beside(&program.file, program, &release?)
}

/// The same for a copy of a program: the signed files are those beside `original`.
pub fn check_beside(original: &Path, program: &Program, release: &VerifyKeys) -> Result<(), String> {
    let (record, signature) = files_of(original);
    if !record.exists() && original.with_file_name("manifest.sig").is_file() {
        let folder = original.parent().ok_or("the program has no folder")?;
        return crate::program_source::names(folder, program, release, crate::clock::now_ms() / 1000);
    }
    let text = read_part(&record, "signed record", MOST_RECORD_BYTES)?;
    let sig = read_part(&signature, "signature of the record", cache_trust::MOST_SIG_BYTES)?;
    verify(&text, &sig, release, program)
}

/// Whether the program may go to a node: its record verifies under the release key of this build.
pub fn check(program: &Program) -> Result<(), String> {
    check_with(program, cache_trust::release_key())
}

#[cfg(test)]
#[path = "update_record_test.rs"]
mod tests;
