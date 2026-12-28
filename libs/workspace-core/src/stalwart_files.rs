//! The files of a release of the mail server: where they are, and the SHA-256 each must have.
//!
//! The install and the upgrade take a file only when its SHA-256 is known here BEFORE the download. A checksum that lies next to
//! the file on the same server says only that the download was whole. A release without a hash for the CPU of the server is not
//! installed ([`ReleaseFile`] is missing): the script stops before it fetches anything.

use crate::stalwart_plan::{DEFAULT_CLI, DEFAULT_STALWART};

/// The most bytes one file of a release may have (the server of 1.4.0 has 72 MB).
pub const MAX_FILE_BYTES: u64 = 400 * 1024 * 1024;
/// The most addresses one file may have.
pub const MAX_ADDRESSES: usize = 4;

/// The two programs of a release.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Program {
    /// `stalwart`, the mail server.
    Server,
    /// `stalwart-cli`, the tool that sets it up.
    Tool,
}

impl Program {
    /// The name of the archive of the program for `triple`.
    #[must_use]
    pub fn archive(self, triple: &str) -> String {
        match self {
            Program::Server => format!("stalwart-{triple}.tar.gz"),
            Program::Tool => format!("stalwart-cli-{triple}.tar.xz"),
        }
    }

    /// The address of the archive at the project's own releases.
    #[must_use]
    pub fn published_at(self, version: &str, triple: &str) -> String {
        let repository = match self {
            Program::Server => "stalwart",
            Program::Tool => "cli",
        };
        format!("https://github.com/stalwartlabs/{repository}/releases/download/{version}/{}", self.archive(triple))
    }
}

/// One file of a release that was checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseFile {
    pub program: Program,
    /// The tag (`v1.3.2`).
    pub version: String,
    pub triple: String,
    /// 64 lower-case hexadecimal digits.
    pub sha256: String,
    pub size: u64,
    /// Where the file is, in the order they are tried. The bytes are the same everywhere: the hash decides.
    pub addresses: Vec<String>,
}

impl ReleaseFile {
    /// A file at the project's own releases.
    #[must_use]
    pub fn published(program: Program, version: &str, triple: &str, sha256: &str, size: u64) -> ReleaseFile {
        ReleaseFile {
            program,
            version: version.to_string(),
            triple: triple.to_string(),
            sha256: sha256.to_string(),
            size,
            addresses: vec![program.published_at(version, triple)],
        }
    }

    /// Whether the entry can be used: a whole hash, a size within the cap, and https addresses without a character that means
    /// something to a shell.
    #[must_use]
    pub fn is_sound(&self) -> bool {
        let hash = self.sha256.len() == 64 && self.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        let size = self.size > 0 && self.size <= MAX_FILE_BYTES;
        let addresses = !self.addresses.is_empty()
            && self.addresses.len() <= MAX_ADDRESSES
            && self.addresses.iter().all(|a| a.starts_with("https://") && a.len() <= 300 && a.bytes().all(|b| b.is_ascii_alphanumeric() || b"/:._-+%".contains(&b)));
        hash && size && addresses
    }
}

/// The files of [`DEFAULT_STALWART`] and [`DEFAULT_CLI`]. When the version moves on, the old lines stay (with their versions written
/// out): a server that still has that release can get the same files again. The hashes are the ones of the releases of the project on 2026-12-28 (the tool: 2026-12-21); each
/// file was downloaded, hashed, and its build attestation checked (`gh attestation verify`).
static PINNED: [(Program, &str, &str, &str, u64); 4] = [
    (Program::Server, DEFAULT_STALWART, "x86_64-unknown-linux-musl", "bd044583a66aedfeb5ca833841f3b814b0cec942f32d7351669ec65d5d3f5ba3", 72_014_531),
    (Program::Server, DEFAULT_STALWART, "aarch64-unknown-linux-musl", "5ecca4e9198e5ff8c98e53d019fd5847da133f4db73c649b59dc2a78c62b6f41", 66_944_595),
    (Program::Tool, DEFAULT_CLI, "x86_64-unknown-linux-musl", "c8d7a0525b1e4ecb15554e4abaac9cd4c675cb71e046f2b8884091ea958e3827", 3_383_924),
    (Program::Tool, DEFAULT_CLI, "aarch64-unknown-linux-musl", "50ed6fb74fccd97d42d0c0c18921b9fc2b7ea87eb33f494d2a8263ac74d3d4f7", 2_937_592),
];

/// The files this build of the app may install.
#[must_use]
pub fn pinned() -> Vec<ReleaseFile> {
    PINNED.iter().map(|(program, version, triple, sha256, size)| ReleaseFile::published(*program, version, triple, sha256, *size)).collect()
}

/// The most builds of one program the download tries.
pub const MAX_BUILDS: usize = 4;

/// The sound entries of `program` in `version` for `triple`, in the order they are tried. Two entries are two builds of the same
/// version, each with its own hash.
#[must_use]
pub fn find_all<'a>(files: &'a [ReleaseFile], program: Program, version: &str, triple: &str) -> Vec<&'a ReleaseFile> {
    let mut found: Vec<&ReleaseFile> = Vec::new();
    for file in files.iter().filter(|f| f.program == program && f.version == version && f.triple == triple && f.is_sound()) {
        if found.len() < MAX_BUILDS && !found.iter().any(|known| known.sha256 == file.sha256) {
            found.push(file);
        }
    }
    found
}

/// The first of [`find_all`].
#[must_use]
pub fn find<'a>(files: &'a [ReleaseFile], program: Program, version: &str, triple: &str) -> Option<&'a ReleaseFile> {
    find_all(files, program, version, triple).into_iter().next()
}

#[cfg(test)]
#[path = "stalwart_files_test.rs"]
mod stalwart_files_test;
