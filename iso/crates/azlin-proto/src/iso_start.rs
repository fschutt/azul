//! What an ISO for one server holds besides the kernel, and how AzCtl and the server that starts from it find each other.
//!
//! ```text
//! AzCtl                                                 the server, started from the ISO
//! takes the ISO of the release, whose file FILE is empty
//! writes node.json and the claim of its computer there
//!                         the ISO goes to the provider
//!                                                       the boot loader hands FILE to the kernel, the kernel unpacks it into FOLDER
//!                                                       init sets the network up and takes the claim: from now on it belongs to that computer
//! calls PORT, both sides prove who they are
//! sends signed orders: which disks are there, write the image to this one
//! ```
//!
//! **The provider keeps the ISO, so nothing in it is worth anything for long.** The claim is a public key. The join code works once, and the link between
//! the two ([`link_seed`]) ends with the set-up: after it the server starts the node on its disk and takes no more orders this way.
//!
//! The file has the form that the kernel unpacks (`cpio`, form `newc`), because the kernel of a node has no driver for a CD: what it does not get from
//! the boot loader it never sees.

use zeroize::Zeroizing;

use crate::{
    keys::Seed,
    node_json::{JoinCode, NodeJson},
};

/// Where the file lies in the ISO. The name is short, so it is the same in each of the three lists of names that an ISO has.
pub const FILE: &str = "azlin/start.cpi";
/// Its length, always. The release makes it of zeros, which the kernel passes over, and AzCtl writes over them.
pub const LENGTH: usize = 32 * 1024;
/// The folder of a running server that the kernel unpacks it into.
pub const FOLDER: &str = "azlin-iso";
/// The files in it.
pub const NODE: &str = "node.json";
pub const CLAIM: &str = "claim";

/// What the boot menu of the ISO adds to the command line of the kernel.
pub const MARK: &str = "azlin.start=iso";
/// What the node on the disk is told when it was started by way of the ISO: it is still in the drive.
pub const STILL_THERE: &str = "azlin.iso=in-the-drive";

/// Where the server takes orders. Nothing else runs on it, and this port is open at every provider, because it is the one of the node's storage.
pub const PORT: u16 = 443;
/// The name of the network of these two, for the proofs on their link.
pub const NETWORK: &str = "azlin-iso-start";
/// The most of an answer. The longest is the list of the disks.
pub const ANSWER_MOST: usize = 4 << 20;

/// What a link is for: one of these words comes first on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asks {
    /// Whose orders the server takes, and which number it drew for itself.
    Claim,
    /// To carry out one order.
    Order,
}

impl Asks {
    pub const ALL: [Asks; 2] = [Asks::Claim, Asks::Order];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Asks::Claim => "claim",
            Asks::Order => "order",
        }
    }

    #[must_use]
    pub fn parse(word: &[u8]) -> Option<Asks> {
        Asks::ALL
            .into_iter()
            .find(|asks| asks.word().as_bytes() == word)
    }
}

/// The program that a claim names is a part of the kernel of the ISO, and the release signs that. So a claim names the release in place of a digest of the
/// file: these bytes stand for the program on both sides. `version` is that of the image, with or without the `v` in front.
#[must_use]
pub fn stands_for_the_program(version: &str) -> Vec<u8> {
    let version = version.strip_prefix('v').unwrap_or(version);
    format!("azlin-iso-start {version}").into_bytes()
}

/// The seed of the key with which the server proves itself on the link. Both sides reckon it from the join code, and nobody else has that.
///
/// It is another key than the one that asks to join, so neither proof counts for the other.
#[must_use]
pub fn link_seed(code: &JoinCode) -> Seed {
    Seed(blake3::derive_key(
        "azlin iso start 2026-12-30 link of the set-up",
        code.expose().as_bytes(),
    ))
}

/// What a disk is marked with after it was written from this ISO. Nobody finds the join code from it.
#[must_use]
pub fn mark_of(code: &JoinCode) -> String {
    let mark = blake3::derive_key(
        "azlin iso start 2026-12-30 mark on the disk",
        code.expose().as_bytes(),
    );
    hex::encode(mark)
}

/// Why no file was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoFile {
    /// The settings and the claim are longer than [`LENGTH`].
    TooLong,
}

impl std::fmt::Display for NoFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoFile::TooLong => {
                write!(
                    f,
                    "the settings of the server do not fit into {LENGTH} bytes"
                )
            }
        }
    }
}

impl std::error::Error for NoFile {}

/// The file for one server: [`LENGTH`] bytes. `claim` is `azlin_orders::Claim::to_bytes`.
///
/// # Errors
///
/// [`NoFile`].
pub fn to_file(node: &NodeJson, claim: &[u8]) -> Result<Zeroizing<Vec<u8>>, NoFile> {
    let node = node.to_file().map_err(|_| NoFile::TooLong)?;
    // of its whole length from the start: a buffer that grows leaves the join code behind in memory
    let mut file = Zeroizing::new(Vec::with_capacity(LENGTH));
    for entry in [
        Entry::folder(FOLDER),
        Entry::file(&format!("{FOLDER}/{NODE}"), &node),
        Entry::file(&format!("{FOLDER}/{CLAIM}"), claim),
        Entry::end(),
    ] {
        entry.write_to(&mut file)?;
    }
    file.resize(LENGTH, 0);
    Ok(file)
}

/// One file or folder of an archive that the kernel unpacks. Only root can open it.
struct Entry<'a> {
    name: String,
    mode: u32,
    content: &'a [u8],
}

/// The kernel ends at the entry with this name.
const END: &str = "TRAILER!!!";
const IS_FOLDER: u32 = 0o040_000;
const IS_FILE: u32 = 0o100_000;

impl<'a> Entry<'a> {
    fn folder(name: &str) -> Entry<'a> {
        Entry {
            name: name.to_string(),
            mode: IS_FOLDER | 0o700,
            content: &[],
        }
    }

    fn file(name: &str, content: &'a [u8]) -> Entry<'a> {
        Entry {
            name: name.to_string(),
            mode: IS_FILE | 0o600,
            content,
        }
    }

    fn end() -> Entry<'a> {
        Entry {
            name: END.to_string(),
            mode: 0,
            content: &[],
        }
    }

    /// Six letters, thirteen numbers of eight digits, the name and a zero, zeros up to a length that four divides, the content, and zeros once more.
    fn write_to(&self, file: &mut Vec<u8>) -> Result<(), NoFile> {
        let length = |bytes: usize| u32::try_from(bytes).map_err(|_| NoFile::TooLong);
        let links = if self.mode & IS_FOLDER == 0 { 1 } else { 2 };
        let numbers = [
            // inode: 0 for all, and none of them has a second name
            0,
            self.mode,
            // user, group
            0,
            0,
            links,
            // when it was changed
            0,
            length(self.content.len())?,
            // the devices
            0,
            0,
            0,
            0,
            length(self.name.len() + 1)?,
            // a sum, which this form does not have
            0,
        ];
        let head = 6 + 8 * numbers.len();
        let whole = (head + self.name.len() + 1).next_multiple_of(4)
            + self.content.len().next_multiple_of(4);
        if file.len() + whole > LENGTH {
            return Err(NoFile::TooLong);
        }
        file.extend_from_slice(b"070701");
        for number in numbers {
            file.extend_from_slice(format!("{number:08x}").as_bytes());
        }
        file.extend_from_slice(self.name.as_bytes());
        file.push(0);
        file.resize(file.len().next_multiple_of(4), 0);
        file.extend_from_slice(self.content);
        file.resize(file.len().next_multiple_of(4), 0);
        Ok(())
    }
}

/// The settings of a server, for tests. A code with another letter is another code.
///
/// # Panics
///
/// The form of the file has changed.
#[cfg(any(test, feature = "pins"))]
#[must_use]
#[allow(clippy::panic, reason = "only tests call it")]
pub fn a_node(code: char) -> NodeJson {
    let text = format!(
        r#"{{"v":1,"join_code":"{}{code}","net":[{{"card":"96:00:03:a1:b2:c3","dhcp":true}}]}}"#,
        JoinCode::BEGINS
    );
    match crate::node_json::read(text.as_bytes()) {
        Ok(crate::node_json::Given::Here(node)) => node,
        other => panic!("{other:?}"),
    }
}

#[cfg(test)]
#[path = "iso_start_test.rs"]
mod iso_start_test;
