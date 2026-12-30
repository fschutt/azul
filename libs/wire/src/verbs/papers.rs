//! The signed documents that travel in more than one message: what the metadata group says about a list, the receipt of a server for a pack, the
//! address of a device, and the proof that a right has ended.
//!
//! `TeamHead`, `SpaceHead`, `SignedTime` and `SignedEnds` are checked by `azlin_chain`, `PeerAddress` by `azlin_regbase`. Here is only their form in a
//! message, and a value of these types says nothing about a signature.

use azlin_content::PackName;
use azlin_regbase::{AccountId, DeviceId, Domain, LeaderTime, MetaGroupId, SignerId, SpaceId};
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};

use crate::{
    bad::Bad,
    body::Body,
    ids::{HeadNumber, MapMark, NodeId, ObjectName, PeerId, TreeHash},
    limits::{LOG_ENDS_MOST, PROOF_ENTRIES_MOST, RECEIPTS_MOST, SHARDS_MOST, TIME_PATH_MOST},
    values::{List, Setting, ShardPlace, Signatures, TreePlace, TreeRows},
    verbs::{
        chain::{SpaceEntry, TeamEntry},
        places::{RecordPlace, WhichLog},
    },
};

// ---- what the metadata group signs ----

header! {
    /// The newest entry of the team log, and the root of the tree over everybody who belongs to the account now (`azlin-team-head-v1`).
    ///
    /// A device gives a key to somebody only when it has one of these that is at most ten minutes old: a server that keeps the newest entries for
    /// itself cannot make it give the key to a member who was removed.
    TeamHead {
        1 must account: AccountId,
        2 must seq: ChainSeq,
        3 must hash: Hash48,
        /// The newest restore that brought back the metadata.
        4 must restores: RestoreEpoch,
        /// The root of the tree over the rows of now: members, devices, groups. [`crate::verbs::MemberProof`] shows single rows of it.
        5 must state: TreeHash,
        6 must signed: LeaderTime,
        7 must signer: SignerId,
        8 must signatures: Signatures,
    }
}

choice! {
    /// How far the log of a space goes, the one of its files. `restores` counts for this space: a `restore_as_of` of this one space is in it too.
    #[derive(Copy)]
    LogOfFiles {
        /// It has no entry. `next` is the number that the first one gets: a space that was set back to empty goes on counting.
        1 Never { next: HeadNumber, restores: RestoreEpoch },
        2 At { entry: HeadNumber, restores: RestoreEpoch },
    }
}

header! {
    /// The newest entry of the list of the members of a space, and how far its files go (`azlin-space-head-v1`).
    SpaceHead {
        1 must account: AccountId,
        2 must space: SpaceId,
        3 must seq: ChainSeq,
        4 must hash: Hash48,
        /// The newest restore that brought back the metadata. A `restore_as_of` does not count here: its record has no row for a list of members.
        5 must restores: RestoreEpoch,
        6 must log: LogOfFiles,
        7 must signed: LeaderTime,
        8 must signer: SignerId,
        9 must signatures: Signatures,
    }
}

header! {
    /// The time, signed by the metadata group for whoever asked (`azlin-time-v1`). The group signs once for many who asked: `root` is over all
    /// their random numbers, and `path` shows that the one of this device is among them. So nobody can show it an old time.
    SignedTime {
        1 must group: MetaGroupId,
        2 must time: LeaderTime,
        /// How many asked.
        3 must rows: TreeRows,
        4 must root: TreeHash,
        5 must signer: SignerId,
        6 must signatures: Signatures,
        /// The place of this device's number in the tree. This and the path belong to the one who asked, and are not signed.
        7 must place: TreePlace,
        8 must path: List<TreeHash, 0, TIME_PATH_MOST>,
    }
}

header! {
    /// How far one log goes.
    #[derive(Copy)]
    EndOfLog {
        1 must log: WhichLog,
        2 must end: RecordPlace,
    }
}

header! {
    /// How far each log of a space goes (`azlin-log-ends-v1`). A new key of the space names this table, and what somebody who was removed writes behind
    /// an end counts for nobody. The logs stand in the order of their names; one that has no record is not among them.
    SignedEnds {
        1 must account: AccountId,
        2 must space: SpaceId,
        3 must at: LeaderTime,
        4 must ends: List<EndOfLog, 0, LOG_ENDS_MOST>,
        5 must signer: SignerId,
        6 must signatures: Signatures,
    }
}

impl Body for SignedEnds {
    fn check(&self) -> Result<(), Bad> {
        ends_rise(self.ends.as_slice())
    }
}

/// Each log once and in order.
pub(crate) fn ends_rise(ends: &[EndOfLog]) -> Result<(), Bad> {
    if ends.is_sorted_by(|one, next| one.log < next.log) {
        Ok(())
    } else {
        Err(Bad::NotAllowed { field: "ends" })
    }
}

// ---- the address of a device ----

header! {
    /// Where a device answers other devices of the same people directly (`azlin-peer-v1`). The device signs it itself, so a server cannot say that
    /// Anna's phone is at the server's own address. Whoever reads it also looks whether the device is still in the team log.
    PeerAddress {
        1 must device: DeviceId,
        2 must peer: PeerId,
        /// At most an hour ahead.
        3 must until: LeaderTime,
        /// Over the three fields above.
        4 must signatures: Signatures,
    }
}

// ---- the receipt for a pack ----

/// What stands in front of the bytes of a [`ReceiptText`] when a server signs it.
pub const PACK_RECEIPT_V1: Domain = Domain::new("azlin-pack-receipt-v1");

header! {
    /// What a server signs in a [`PackReceipt`], as [`crate::head::Header::encode`] writes it, under [`PACK_RECEIPT_V1`].
    ReceiptText {
        1 must node: NodeId,
        2 must space: SpaceId,
        3 must name: ObjectName,
        4 must hash: PackName,
        5 must parts: List<ShardPlace, 1, SHARDS_MOST>,
        6 must map: MapMark,
        7 must time: LeaderTime,
    }
}

header! {
    /// One server says that these parts of the object lie on its disks. How many different parts are enough stands in the signed map.
    PackReceipt {
        1 must node: NodeId,
        2 must space: SpaceId,
        3 must name: ObjectName,
        4 must hash: PackName,
        /// By their places, each once and in order. A part may stand in the receipt of another server too: it lies there a second time. Whoever counts
        /// takes different parts and never receipts.
        5 must parts: List<ShardPlace, 1, SHARDS_MOST>,
        /// The map by which this server checked the request.
        6 must map: MapMark,
        7 must time: LeaderTime,
        8 must signatures: Signatures,
    }
}

impl PackReceipt {
    /// What the signatures are over.
    #[must_use]
    pub fn text(&self) -> ReceiptText {
        ReceiptText {
            node: self.node,
            space: self.space,
            name: self.name.clone(),
            hash: self.hash,
            parts: self.parts.clone(),
            map: self.map,
            time: self.time,
        }
    }
}

header! {
    /// The body of the answer to `pack_commit`: a receipt of each server that has parts of the object, in the order of the servers.
    PackReceipts {
        1 must receipts: List<PackReceipt, 1, RECEIPTS_MOST>,
    }
}

impl Body for PackReceipts {
    /// One server has one receipt, and in it each part once. So the same receipt five times is not five servers.
    fn check(&self) -> Result<(), Bad> {
        let receipts = self.receipts.as_slice();
        if !receipts.is_sorted_by(|one, next| one.node < next.node) {
            return Err(Bad::NotAllowed { field: "receipts" });
        }
        receipts
            .iter()
            .try_for_each(|receipt| receipt.parts.rises("parts"))
    }
}

// ---- the proof that a right has ended ----

header! {
    /// The body of `revoked` and of `forbidden` with [`crate::refuse::WhyForbidden::Ended`]: the signed entry that ended the right, those that gave its
    /// signer the right to do it, back to the first one, and the signed heads. A device that is told to erase itself, or that it is out, checks this and
    /// acts. Without it the device closes and deletes nothing: a server alone cannot empty the computers of a company.
    ///
    /// Example: Carl takes Anna's laptop out. The laptop gets Carl's entry `device_remove`, the entries with which Carl became an admin, and the
    /// head of the team log.
    EndProof {
        /// The entries of the team log, in their order. Together with those of the space there are at most 32.
        1 must team: List<TeamEntry, 0, PROOF_ENTRIES_MOST>,
        /// The entries of the list of the members of the space, when the right was one in a space.
        2 must space: List<SpaceEntry, 0, PROOF_ENTRIES_MOST>,
        3 must team_head: TeamHead,
        4 must space_head: Setting<SpaceHead>,
    }
}

impl Body for EndProof {
    fn check(&self) -> Result<(), Bad> {
        let (team, space) = (self.team.as_slice(), self.space.as_slice());
        match team.len() + space.len() {
            0 => return Err(Bad::Missing { field: "team" }),
            1..=32 => {}
            _ => return Err(Bad::OverLimit { field: "team" }),
        }
        match &self.space_head {
            Setting::Unset if !space.is_empty() => Err(Bad::Missing {
                field: "space_head",
            }),
            Setting::Unset | Setting::Is(_) => Ok(()),
        }
    }
}

const _: () = assert!(
    PROOF_ENTRIES_MOST == 32,
    "`EndProof::check` counts the entries of both lists together up to this number"
);
