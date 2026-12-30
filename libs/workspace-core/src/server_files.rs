//! The program that copies the mail into the drive, and how the app gets it for a server.
//!
//! The program is one file, `azdrive`, with two sides that run as two services with an account each: the deliver side (`azlin-deliver`) sees the plain
//! mail and has no key of the storage, the sync side (`azlin-sync`) has the key of the storage and sees only sealed files.
//!
//! ```text
//! pinned list -> the entry for the processor of the server -> download, or a file of this computer -> compared with its hash
//!     -> the order `drive-bring` (crate::server_orders::drive): the server makes the accounts, the folders and both services
//! ```

use std::{
    fs,
    io::Read as _,
    path::Path,
};

use azul_storage::transport::Transport;
use serde::{Deserialize, Serialize};

use crate::{
    download::{fetch, sha256_of, Fetched},
    server_orders::program::Version,
    words::{Outcome, Words},
};

/// The name of the program.
pub static PROGRAM: &str = "azdrive";
/// The user of the deliver side: sees the plain mail, holds the Stalwart passwords.
pub static DELIVER_USER: &str = "azlin-deliver";
/// The largest program. An order takes no more.
pub const MAX_PROGRAM_BYTES: u64 = azlin_root::drive::FILE_MOST;

/// The program at a pinned version, for one processor. The list comes from the release of the program, and the app has it built in, so a download that
/// differs is refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerBinary {
    /// `azdrive`.
    pub name: String,
    /// `0.2.0`.
    pub version: String,
    /// `x86_64-unknown-linux-musl` or `aarch64-unknown-linux-musl`.
    pub target: String,
    /// The address of the file (https). May be empty when `local_path` is set.
    #[serde(default)]
    pub url: String,
    /// The SHA-256 of the file, 64 hexadecimal digits.
    pub sha256: String,
    pub size: u64,
    /// A file on the machine of the app, for a test of a program that is not published. A relative path is read from the folder of the list. When it is
    /// set it wins over `url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
}

impl ServerBinary {
    /// The version, for the order.
    ///
    /// # Errors
    ///
    /// `azworkspace-deliver-binary-bad` with the field `version`.
    pub fn number(&self) -> Outcome<Version> {
        Version::try_from(self.version.as_str()).map_err(|_| Words::new("azworkspace-deliver-binary-bad").arg("name", &self.name).arg("field", "version"))
    }

    pub(crate) fn check(&self) -> Outcome<()> {
        let bad = |what: &str| Err(Words::new("azworkspace-deliver-binary-bad").arg("name", &self.name).arg("field", what));
        if self.name != PROGRAM {
            return bad("name");
        }
        if Version::try_from(self.version.as_str()).is_err() {
            return bad("version");
        }
        if self.sha256.len() != 64 || !self.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return bad("sha256");
        }
        let url_ok = |url: &str| url.starts_with("https://") && url.len() <= 512 && url.bytes().all(|b| b.is_ascii_graphic() && b != b'\'' && b != b'"' && b != b'\\' && b != b'`' && b != b'$');
        if let Some(path) = &self.local_path {
            if path.is_empty() || path.len() > 512 || path.bytes().any(|b| b < 0x20 || b == 0x7f) {
                return bad("local_path");
            }
        }
        // the local file wins over an address; an address that is there as well is still checked
        if (self.local_path.is_none() || !self.url.is_empty()) && !url_ok(&self.url) {
            return bad("url");
        }
        if self.size == 0 || self.size > MAX_PROGRAM_BYTES {
            return bad("size");
        }
        Ok(())
    }
}

/// The entry of the list for a server whose programs are built for `triple`.
///
/// # Errors
///
/// `azworkspace-deliver-binaries` when the list has none.
pub fn chosen_binary<'a>(binaries: &'a [ServerBinary], triple: &str) -> Outcome<&'a ServerBinary> {
    binaries.iter().find(|binary| binary.name == PROGRAM && binary.target == triple).ok_or_else(|| Words::new("azworkspace-deliver-binaries").arg("target", triple))
}

/// Gets the program of an entry. `list_dir` is the folder of the list.
///
/// # Errors
///
/// `azworkspace-deliver-binary-bad`: the entry is not valid, or its local file is not the one that it names. `azworkspace-install-checksum`: the address has
/// another file. `azworkspace-install-download`: it has none.
pub fn program(binary: &ServerBinary, list_dir: &Path, http: &dyn Transport) -> Outcome<Vec<u8>> {
    binary.check()?;
    let sha256 = binary.sha256.to_ascii_lowercase();
    let Some(path) = &binary.local_path else {
        let why = match fetch(http, &binary.url, &sha256, binary.size) {
            Fetched::Whole(program) => return Ok(program),
            Fetched::Other => "azworkspace-install-checksum",
            Fetched::Nothing => "azworkspace-install-download",
        };
        return Err(Words::new(why).arg("file", &binary.name));
    };
    let bad = || Words::new("azworkspace-deliver-binary-bad").arg("name", &binary.name).arg("field", "local_path");
    let mut program = Vec::new();
    // an absolute path stays as it is. One byte more than expected shows that the file is another one
    fs::File::open(list_dir.join(path)).and_then(|file| file.take(binary.size + 1).read_to_end(&mut program)).map_err(|_| bad())?;
    if program.len() as u64 == binary.size && sha256_of(&program) == sha256 { Ok(program) } else { Err(bad()) }
}

/// The public drop key of the drive (the audit's header: a suite id and the key id).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropKey {
    pub suite: u16,
    /// The first 16 bytes of the SHA-384 of the bundle, 32 hexadecimal digits.
    pub key_id: String,
    /// The public bundle, in base64 (1600 bytes for suite 5).
    pub public: String,
}
