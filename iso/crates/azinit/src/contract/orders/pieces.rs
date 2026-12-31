//! What the operator asks of the pieces on the disks: how many are whole, where one lies, and what is done about them.
//!
//! A file is cut into chunks. Each chunk is stored as six pieces on six disks, and any four of them give it back. The chunks lie in groups, and all
//! chunks of a group have their pieces on the same six disks.

use azlin_proto::admin_doc::{KeyRequest, PgDiskList, PgDiskRequest, PgIndexDoc, PgObjectDoc};
use azlin_proto::pghealth::{CompactProgress, NodeCheck, PgHealth};
use azlin_proto::placement::locate::ChunkWhere;
use azlin_proto::placement::DiskId;
use azlin_proto::units::{Secs, UnixSecs};
use serde::{Deserialize, Serialize};

/// An order about the pieces that one server has, or about the groups that it looks after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum PiecesOrder {
    /// How many groups are whole, and what is being copied.
    Health,
    /// Reads all six pieces of some chunks and compares them with each other.
    Check {
        groups: Groups,
        chunks: Chunks,
    },
    /// On which disks the pieces of this chunk are. `chunk` is its number, 32 hex digits.
    Where {
        chunk: String,
    },
    /// The pieces on one disk, a page at a time.
    OnDisk(PgDiskRequest),
    /// The chunks of an object.
    OfObject(KeyRequest),
    /// Makes missing pieces again. It looks at once, and does not wait for its next round.
    Repair(First),
    /// Copies nothing for a while. *Example:* the operator pulls a disk and puts it back a minute later.
    Pause {
        how_long: Pause,
    },
    Resume,
    /// Reads every piece of a disk.
    Scrub {
        disk: DiskId,
        reads: Reads,
    },
    /// Whether [`PiecesOrder::Compact`] would begin now.
    MayCompact {
        disk: DiskId,
    },
    /// Writes the pieces of a disk again without the gaps. The disk is out of service meanwhile, and the other disks answer for it.
    Compact {
        disk: DiskId,
    },
    /// The disk comes back as it was.
    StopCompacting {
        disk: DiskId,
    },
    /// The sum over the list of pieces of a disk, to compare two copies of it.
    Index {
        disk: DiskId,
    },
}

/// Which groups are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Groups {
    /// So many, chosen by chance among those that this server looks after and that are not empty.
    ByChance(u32),
    /// This one. The server says no when another one looks after it.
    This(u32),
}

/// How many chunks of a group are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Chunks {
    OneOfEach,
    All,
}

/// What is repaired first. Everything else follows after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum First {
    /// The group that has the fewest pieces left.
    TheWorst,
    Disk(DiskId),
    Group(u32),
}

/// A pause ends by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Pause {
    /// As long as the server does it when nobody says for how long.
    AsUsual,
    For(Secs),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reads {
    /// The head of each piece.
    Heads,
    /// Every byte.
    Everything,
}

/// What came of a [`PiecesOrder`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PiecesDone {
    Health(Box<PgHealth>),
    Checked(Box<NodeCheck>),
    At(ChunkWhere),
    OnDisk(PgDiskList),
    OfObject(PgObjectDoc),
    /// The round runs now, after this answer.
    Repairs,
    Pauses {
        until: UnixSecs,
    },
    CopiesAgain,
    Scrubs,
    MayCompact,
    Compacts(CompactProgress),
    /// `None`: this disk was not being compacted since the server started.
    StopsCompacting(Option<CompactProgress>),
    Index(PgIndexDoc),
}

impl PiecesOrder {
    /// Whether it only looks, and leaves everything as it is.
    #[must_use]
    pub const fn looks(&self) -> bool {
        match self {
            PiecesOrder::Health
            | PiecesOrder::Where { .. }
            | PiecesOrder::OnDisk(_)
            | PiecesOrder::OfObject(_)
            | PiecesOrder::MayCompact { .. }
            | PiecesOrder::Index { .. } => true,
            // a piece that turns out to be wrong is made again at once
            PiecesOrder::Check { .. }
            | PiecesOrder::Repair(_)
            | PiecesOrder::Pause { .. }
            | PiecesOrder::Resume
            | PiecesOrder::Scrub { .. }
            | PiecesOrder::Compact { .. }
            | PiecesOrder::StopCompacting { .. } => false,
        }
    }

    pub(super) const fn word(&self) -> &'static str {
        match self {
            PiecesOrder::Health => "pieces-health",
            PiecesOrder::Check { .. } => "check-pieces",
            PiecesOrder::Where { .. } => "where-is-chunk",
            PiecesOrder::OnDisk(_) => "pieces-on-disk",
            PiecesOrder::OfObject(_) => "chunks-of-object",
            PiecesOrder::Repair(_) => "repair-pieces",
            PiecesOrder::Pause { .. } => "pause-repair",
            PiecesOrder::Resume => "resume-repair",
            PiecesOrder::Scrub { .. } => "scrub-disk",
            PiecesOrder::MayCompact { .. } => "may-compact-disk",
            PiecesOrder::Compact { .. } => "compact-disk",
            PiecesOrder::StopCompacting { .. } => "stop-compacting-disk",
            PiecesOrder::Index { .. } => "index-of-disk",
        }
    }
}
