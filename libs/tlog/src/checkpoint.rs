//! Checkpoints: the signed head of the log (C2SP `tlog-checkpoint`; planning/architecture.md section 2.20:
//! "a Merkle tree whose checkpoints independent witnesses cosign").
//!
//! The note text of a checkpoint is `<origin>\n<tree size>\n<base64 root>\n` and then zero or more extension
//! lines, each non-empty (C2SP: "at least three non-empty lines"; "extension lines, if any, MUST be
//! non-empty"). The tree size is an ASCII decimal without leading zeros; the root is the canonical base64
//! of the root of the tree; a tree of size zero has the root of the empty tree (C2SP `tlog-witness`).
//! This crate limits the extensions (the spec does not): at most [`MAX_EXTENSIONS`] lines of at most
//! [`MAX_EXTENSION_BYTES`] bytes and without a control character (T7), and the tree size: a checkpoint never
//! names more than [`MAX_LEAVES`] leaves (2^32, the limit of `azlin-merkle`'s tree, where the proofs have at
//! most 33 hashes; the coordinator's note on the Merkle drift rows X-DELTA-W1S45B-4 and -6). The log signs
//! the text with an Ed25519 signature of type `0x01` or a signature set of a strong type
//! ([`sign_checkpoint`]); a witness cosigns the same text.
//!
//! # The tree algorithm
//!
//! The root has the width of the tree algorithm of the log (`azlin_merkle::TreeAlg`): 32 bytes for algorithm 1
//! (SHA-256, RFC 9162) and 48 bytes for algorithm 2 (SHA-384). The text of a log of algorithm 1 is the text
//! of C2SP, byte for byte, and carries no mark. The text of every other log starts its extension lines
//! with the reserved line `azlin-tree-alg <id>` (the id in ASCII decimal, for example `azlin-tree-alg 2`).
//! The line is inside the signed text, so a relay cannot add it, strip it or change it. The rules:
//!
//! - algorithm 1 has no line. A line that names algorithm 1 is refused ([`CheckpointError::TreeAlgorithmNotCanonical`]),
//!   so a text has one reading;
//! - an id that this build does not know is refused ([`CheckpointError::UnknownTreeAlgorithm`]). Nothing
//!   guesses the algorithm from the width of the root;
//! - the root must have the width of the algorithm ([`CheckpointError::RootLength`]);
//! - the reserved line is never one of the extension lines of the log ([`Checkpoint::extensions`] does not
//!   list it, and [`Checkpoint::new`] refuses an extension that starts like it).
//!
//! The hash of a log is fixed for the life of the log. A witness and a monitor refuse a checkpoint whose
//! algorithm differs from the one they hold for the log.
//!
//! Seam: first callers are `log::Log::checkpoint` (S45-INT-1: AzCtl signs after each release),
//! `policy::Policy::check` and `bundle::verify_bundle` (S45-INT-2, S45-INT-3).

use std::fmt;

use azlin_merkle::{Hash, TreeAlg, TreeSize, UnknownTreeAlg, MAX_LEAVES};

use crate::codec::{b64_decode, b64_encode, parse_decimal, NumberError};
use crate::names::{NameError, Origin};
use crate::note::{Note, NoteError, NoteSig, NoteSigner, SignError, MAX_TEXT_BYTES};

/// The reserved start of the line that names the tree algorithm of a log whose algorithm is not 1. The id
/// follows in ASCII decimal.
const TREE_ALG_PREFIX: &str = "azlin-tree-alg ";

/// The most extension lines of a checkpoint.
pub const MAX_EXTENSIONS: usize = 8;

/// The longest extension line in bytes.
pub const MAX_EXTENSION_BYTES: usize = 256;

/// Why a checkpoint text is refused. Never a string.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CheckpointError {
    /// The text is longer than the note limit.
    TooLarge,
    /// The text does not end in a newline.
    NoFinalNewline,
    /// Fewer than three lines: an origin, a size and a root are all required.
    TooFewLines,
    /// The first line is no origin.
    BadOrigin(NameError),
    /// The size line is no valid decimal (see [`NumberError`]).
    Size(NumberError),
    /// The size is above [`MAX_LEAVES`], the most leaves a log of this crate holds.
    TooManyLeaves,
    /// The root line is not canonical base64.
    RootNotBase64,
    /// The root decodes to a length other than the width of the tree algorithm (32 bytes for algorithm 1, 48
    /// for algorithm 2).
    RootLength,
    /// The number of the `azlin-tree-alg` line is no valid decimal.
    TreeAlgorithm(NumberError),
    /// The `azlin-tree-alg` line names a tree algorithm that this build does not know. The id is given as
    /// the text had it.
    UnknownTreeAlgorithm(u64),
    /// The `azlin-tree-alg` line names algorithm 1, which has no line (the text of algorithm 1 is the C2SP
    /// text).
    TreeAlgorithmNotCanonical,
    /// An extension line starts with the reserved `azlin-tree-alg ` (the line is allowed once, first, for an
    /// algorithm other than 1, and it is no extension of the log).
    ReservedExtension,
    /// A tree of size zero must carry the root of the empty tree.
    EmptyTreeRoot,
    /// An extension line is empty.
    EmptyExtension,
    /// An extension line is longer than [`MAX_EXTENSION_BYTES`].
    ExtensionTooLong,
    /// More than [`MAX_EXTENSIONS`] extension lines.
    TooManyExtensions,
    /// An extension line has a control character below U+0020.
    ExtensionControl,
}

impl fmt::Display for CheckpointError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CheckpointError::TooLarge => f.write_str("the checkpoint text is too large"),
            CheckpointError::NoFinalNewline => {
                f.write_str("the checkpoint text does not end in a newline")
            }
            CheckpointError::TooFewLines => {
                f.write_str("a checkpoint has an origin, a size and a root")
            }
            CheckpointError::BadOrigin(error) => write!(f, "the origin is refused: {error}"),
            CheckpointError::Size(error) => write!(f, "the tree size is refused: {error}"),
            CheckpointError::TooManyLeaves => f.write_str("the tree size is above 2^32 leaves"),
            CheckpointError::RootNotBase64 => f.write_str("the root is not canonical base64"),
            CheckpointError::RootLength => {
                f.write_str("the root does not have the width of the tree algorithm")
            }
            CheckpointError::TreeAlgorithm(error) => {
                write!(f, "the tree algorithm line is refused: {error}")
            }
            CheckpointError::UnknownTreeAlgorithm(id) => {
                write!(f, "the tree algorithm {id} is not known to this build")
            }
            CheckpointError::TreeAlgorithmNotCanonical => {
                f.write_str("the tree algorithm line names algorithm 1, which has no line")
            }
            CheckpointError::ReservedExtension => {
                f.write_str("an extension line starts with the reserved tree algorithm text")
            }
            CheckpointError::EmptyTreeRoot => {
                f.write_str("a tree of size zero has the root of the empty tree")
            }
            CheckpointError::EmptyExtension => f.write_str("an extension line is empty"),
            CheckpointError::ExtensionTooLong => {
                f.write_str("an extension line is longer than 256 bytes")
            }
            CheckpointError::TooManyExtensions => {
                f.write_str("a checkpoint has at most 8 extension lines")
            }
            CheckpointError::ExtensionControl => {
                f.write_str("an extension line has a control character")
            }
        }
    }
}

impl std::error::Error for CheckpointError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CheckpointError::BadOrigin(error) => Some(error),
            CheckpointError::Size(error) => Some(error),
            CheckpointError::TreeAlgorithm(error) => Some(error),
            _ => None,
        }
    }
}

/// The head of a log: its origin, the number of leaves and the root over them, and the extension lines the
/// log chose to add. Made only by [`Checkpoint::new`] and [`Checkpoint::parse_text`].
///
/// Seam: first callers are `log::Log::checkpoint` and the verifiers of S45-INT-2 and S45-INT-3.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Checkpoint {
    origin: Origin,
    size: TreeSize,
    root: Hash,
    extensions: Vec<String>,
}

impl Checkpoint {
    /// A checkpoint; the extension lines are checked as the module documentation says, the size is at most
    /// [`MAX_LEAVES`], and a tree of size zero must have the root of the empty tree of the root's algorithm.
    /// The tree algorithm is the algorithm of `root`.
    pub fn new(
        origin: Origin,
        size: TreeSize,
        root: Hash,
        extensions: Vec<String>,
    ) -> Result<Checkpoint, CheckpointError> {
        if extensions.len() > MAX_EXTENSIONS {
            return Err(CheckpointError::TooManyExtensions);
        }
        for line in &extensions {
            if line.is_empty() {
                return Err(CheckpointError::EmptyExtension);
            }
            if line.len() > MAX_EXTENSION_BYTES {
                return Err(CheckpointError::ExtensionTooLong);
            }
            if line.bytes().any(|b| b < 0x20) {
                return Err(CheckpointError::ExtensionControl);
            }
            if line.starts_with(TREE_ALG_PREFIX) {
                return Err(CheckpointError::ReservedExtension);
            }
        }
        if size.0 > MAX_LEAVES.0 {
            return Err(CheckpointError::TooManyLeaves);
        }
        if size.0 == 0 && root != root.alg().empty_root() {
            return Err(CheckpointError::EmptyTreeRoot);
        }
        Ok(Checkpoint {
            origin,
            size,
            root,
            extensions,
        })
    }

    /// The log's origin.
    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// The number of leaves.
    pub fn size(&self) -> TreeSize {
        self.size
    }

    /// The root over the leaves.
    pub fn root(&self) -> Hash {
        self.root
    }

    /// The tree algorithm of the log: the algorithm of the root.
    pub fn alg(&self) -> TreeAlg {
        self.root.alg()
    }

    /// The extension lines, in order.
    pub fn extensions(&self) -> &[String] {
        &self.extensions
    }

    /// The note text: `<origin>\n<size>\n<base64 root>\n`, the line `azlin-tree-alg <id>` when the algorithm is
    /// not 1, and one line per extension, each with its newline.
    pub fn text(&self) -> String {
        let mut text = format!(
            "{}\n{}\n{}\n",
            self.origin,
            self.size.0,
            b64_encode(self.root.as_bytes())
        );
        if self.alg() != TreeAlg::Sha256 {
            text.push_str(TREE_ALG_PREFIX);
            text.push_str(&self.alg().id().to_string());
            text.push('\n');
        }
        for line in &self.extensions {
            text.push_str(line);
            text.push('\n');
        }
        text
    }

    /// Parses the note text of a checkpoint strictly; `parse_text(cp.text()) == cp` (T6, T7).
    pub fn parse_text(text: &str) -> Result<Checkpoint, CheckpointError> {
        if text.len() > MAX_TEXT_BYTES {
            return Err(CheckpointError::TooLarge);
        }
        let body = text
            .strip_suffix('\n')
            .ok_or(CheckpointError::NoFinalNewline)?;
        let mut lines = body.split('\n').peekable();
        let (Some(origin), Some(size), Some(root)) = (lines.next(), lines.next(), lines.next())
        else {
            return Err(CheckpointError::TooFewLines);
        };
        let origin = Origin::new(origin).map_err(CheckpointError::BadOrigin)?;
        let size = parse_decimal(size).map_err(CheckpointError::Size)?;
        let root = b64_decode(root).ok_or(CheckpointError::RootNotBase64)?;
        // The algorithm is named before the root is read: the width of the root never decides it.
        let alg = match lines.next_if(|line| line.starts_with(TREE_ALG_PREFIX)) {
            Some(line) => {
                let number = line
                    .strip_prefix(TREE_ALG_PREFIX)
                    .ok_or(CheckpointError::TreeAlgorithm(NumberError::NotDecimal))?;
                let id = parse_decimal(number).map_err(CheckpointError::TreeAlgorithm)?;
                match TreeAlg::from_id(id) {
                    Ok(TreeAlg::Sha256) => return Err(CheckpointError::TreeAlgorithmNotCanonical),
                    Ok(alg) => alg,
                    Err(UnknownTreeAlg(id)) => {
                        return Err(CheckpointError::UnknownTreeAlgorithm(id))
                    }
                }
            }
            None => TreeAlg::Sha256,
        };
        let root = Hash::new(alg, &root).map_err(|_| CheckpointError::RootLength)?;
        let mut extensions = Vec::new();
        for line in lines {
            if extensions.len() == MAX_EXTENSIONS {
                return Err(CheckpointError::TooManyExtensions);
            }
            extensions.push(line.to_string());
        }
        Checkpoint::new(origin, TreeSize(size), root, extensions)
    }
}

/// Signs a checkpoint as the log: one signature line of the signer's type (`0x01`, or a strong log type) over
/// the checkpoint text (T1, T4). The
/// result is a note with the log's signature only; witnesses add theirs ([`Note::with_sig`]).
///
/// A checkpoint of a tree algorithm other than 1 is signed by a strong key only, which signs with both
/// halves of its suite. A signer that is not strong is refused with [`SignError::NeedsStrongKey`], so a
/// log of algorithm 2 never has a signature that one half could carry.
///
/// Seam: first caller is `log::Log::checkpoint` for AzCtl's release flow (S45-INT-1), which holds the log
/// key in the Keychain behind Touch ID.
pub fn sign_checkpoint(cp: &Checkpoint, signer: &dyn NoteSigner) -> Result<Note, NoteError> {
    if cp.alg() != TreeAlg::Sha256 && !signer.is_strong() {
        return Err(NoteError::Sign(SignError::NeedsStrongKey));
    }
    let text = cp.text();
    let signature = signer.sign_text(text.as_bytes()).map_err(NoteError::Sign)?;
    let sig = NoteSig::new(signer.name().clone(), signer.key_hash(), signature)?;
    Note::new(text, vec![sig])
}
