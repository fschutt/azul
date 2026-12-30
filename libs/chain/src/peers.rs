//! Heads exchanged between devices (planning/architecture.md section 5.9 "a server could still
//! withhold newer entries from one device, which would keep wrapping keys to a removed member. So
//! ... devices of one account exchange the heads they have seen whenever they meet peer to peer (LAN
//! sync, calls), so a hidden removal shows quickly"; section 6.10 V3 "a restore is
//! announced"; build unit S17, lane W1-S17a).
//!
//! [`compare_peer`] reads a peer's signed head against this device's pin and says what it means; it
//! changes nothing. A peer head this device has not seen yet is the alarm: the server showed the
//! peer a newer head than it showed this device. After `PeerAhead` the device may offer the head to
//! its own pin (`HeadPin::offer`) and fetch the entries it lacks.
//!
//! The restore epoch comes first: heads of different restore epochs are not positions of one
//! timeline, so they are not compared by position. The epoch a device stands in is the newest
//! restore it accepted (or that of its pinned head, when that head was signed later). A peer on an
//! OLDER epoch holds a head of the lost timeline (it has not been announced the restore): ignored,
//! it is behind. A peer on a NEWER epoch has been announced a restore this device has not: it is
//! ahead, and the announcement is what this device was not shown.
//!
//! | the peer's head | verdict |
//! |---|---|
//! | its signature does not verify | `BadSignature` (ignored: a peer's junk is no alarm) |
//! | of a chain this device pins nothing of | `Unpinned` (nothing to compare) |
//! | of a restore epoch below the one this device stands in | `PeerBehind` (ignored: the lost timeline) |
//! | of a restore epoch above the one this device stands in | `PeerAhead(Withheld alarm naming both positions)` |
//! | below this device's pinned position | `PeerBehind` (ignored) |
//! | the pinned head | `Same` (quiet) |
//! | another hash at the pinned position | `Fork(alarm)` |
//! | above the pinned position | `PeerAhead(Withheld alarm naming both positions)` |
//!
//! For the two new heads ([`compare_peer_team`], [`compare_peer_space`]) a peer that knows a later restore is
//! `RestoreNotSeen` and no alarm. An example: the storage was set back in the night, and in the morning Anna's
//! laptop meets her telephone, which has the record already. Nothing was hidden. The laptop asks for the record,
//! and a server that does not give it is the one to name.
//!
//! The files of a space are compared as well. Two heads that say two things about one entry of them prove two
//! histories (`FilesFork`), wherever the member lists are. Files that are only further on are no alarm
//! (`FilesAhead`): new entries come every minute, and Anna's telephone heard of the last one first.

use azlin_regbase::{Beside, Place};
use azlin_seams::{mutant, AccountId, RestoreEpoch};

use crate::entry::{Alarm, ChainId, HeadVerifier, SignedHead};
use crate::heads::{SpaceHead, SpaceLog, TeamHead};
use crate::pin::HeadPin;
use crate::signed::{DocumentRefusal, DocumentVerifier, Signed};

/// What a peer's head means to this device.
///
/// Implements planning/architecture.md section 5.9 ("devices of one account exchange the heads they
/// have seen ... so a hidden removal shows quickly") and section 6.10 V3 (a restore is
/// announced).
///
/// Caller: `compare_peer`; the LAN-sync and call clients (CHAIN-GLUE) react to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PeerVerdict {
    /// The peer holds the head this device holds: nothing to say.
    Same,
    /// The peer is behind this device, by position or by restore epoch: ignored.
    PeerBehind,
    /// The peer holds a newer head than this device has seen, or a head of a restore epoch this
    /// device has not been announced: the server may be withholding entries or the restore. The
    /// alarm names both positions.
    PeerAhead(Alarm),
    /// The peer holds another entry at the position this device holds: a fork.
    Fork(Alarm),
    /// The files of the space have two histories: the peer's head and the one of this device say two things about
    /// one entry of them.
    FilesFork(Alarm),
    /// The member lists are the same, and the peer has heard of later files. The device asks for the newest entry.
    /// When its server goes on without it, the server holds something back.
    FilesAhead {
        /// Where the files are in the head of this device.
        ours: SpaceLog,
        /// Where they are in the head of the peer.
        peer: SpaceLog,
    },
    /// The peer's head does not verify: ignored, no alarm (anybody can send junk).
    BadSignature,
    /// The peer's head is about another account than the one of the two devices: ignored.
    OtherList,
    /// This device pins no head of the peer's chain: there is nothing to compare it with.
    Unpinned,
    /// The peer knows a restore, of the list or of the files, that this device has read no record of. The two
    /// positions say nothing beside each other until it has.
    RestoreNotSeen {
        /// The newest restore that the peer knows.
        peer: RestoreEpoch,
        /// The newest restore that this device knows for them.
        known: RestoreEpoch,
    },
}

impl PeerVerdict {
    /// The alarm to raise, if the verdict is one.
    pub fn alarm(&self) -> Option<&Alarm> {
        match self {
            PeerVerdict::PeerAhead(alarm)
            | PeerVerdict::Fork(alarm)
            | PeerVerdict::FilesFork(alarm) => Some(alarm),
            PeerVerdict::Same
            | PeerVerdict::PeerBehind
            | PeerVerdict::FilesAhead { .. }
            | PeerVerdict::BadSignature
            | PeerVerdict::OtherList
            | PeerVerdict::Unpinned
            | PeerVerdict::RestoreNotSeen { .. } => None,
        }
    }
}

/// Compares the signed head of a peer with this device's pin. The peer's signature is checked first
/// (`v`): a head that does not verify is `BadSignature` and raises nothing.
///
/// Implements planning/architecture.md section 5.9 (a hidden removal shows quickly) and section 6.10
/// V3 (a restore is announced).
///
/// Caller: the peer-to-peer head exchange of the device clients (CHAIN-GLUE: LAN sync, calls).
pub fn compare_peer(local: &HeadPin, peer: &SignedHead, v: &dyn HeadVerifier) -> PeerVerdict {
    if !mutant!("chain_peer_skips_signature_check") && v.verify_head(peer).is_err() {
        return PeerVerdict::BadSignature;
    }
    let chain = peer.head.chain;
    let Some(ours) = local.head(&chain) else {
        return PeerVerdict::Unpinned;
    };
    if !mutant!("chain_peer_epoch_ignored") {
        // Heads of different restore epochs are not positions of one timeline. The epoch this
        // device stands in is the newest restore it accepted, or that of its pinned head when that
        // head was signed later (a head of a restore it has not been announced yet).
        let standing = match local.signed_head(&chain) {
            Some(signed) => signed.epoch.max(local.restore_epoch()),
            None => local.restore_epoch(),
        };
        if peer.epoch < standing {
            return PeerVerdict::PeerBehind;
        }
        if peer.epoch > standing {
            return PeerVerdict::PeerAhead(Alarm::Withheld {
                chain,
                ours: ours.seq,
                peer: peer.head.seq,
            });
        }
    }
    if peer.head.seq < ours.seq {
        return PeerVerdict::PeerBehind;
    }
    if peer.head.seq > ours.seq {
        if mutant!("chain_peer_ahead_is_quiet") {
            return PeerVerdict::Same;
        }
        return PeerVerdict::PeerAhead(Alarm::Withheld {
            chain,
            ours: ours.seq,
            peer: peer.head.seq,
        });
    }
    if peer.head.hash == ours.hash || mutant!("chain_peer_fork_is_quiet") {
        return PeerVerdict::Same;
    }
    PeerVerdict::Fork(Alarm::Fork {
        chain,
        seq: ours.seq,
        have: ours.hash,
        got: peer.head.hash,
    })
}

/// Compares the head of the log of the team `account` that another device of the account holds with this device's
/// pin, as [`compare_peer`].
///
/// Implements planning/architecture.md section 5.9 (a hidden removal shows quickly) and section 6.10 V3 (a
/// restore is announced).
///
/// Caller: the peer-to-peer head exchange of the device clients.
pub fn compare_peer_team(
    local: &HeadPin,
    account: AccountId,
    peer: &Signed<TeamHead>,
    by: &dyn DocumentVerifier,
) -> PeerVerdict {
    match peer.check(account, by) {
        Ok(says) => compare_place(local, says.chain(), says.place),
        Err(refusal) => refused(refusal),
    }
}

/// Compares the head of a space of `account` that another device holds with this device's pin, as
/// [`compare_peer`]: its member list and its files.
///
/// Implements planning/architecture.md section 5.9 (a hidden removal shows quickly) and section 6.10 V3 (a
/// restore is announced).
///
/// Caller: the peer-to-peer head exchange of the device clients.
pub fn compare_peer_space(
    local: &HeadPin,
    account: AccountId,
    peer: &Signed<SpaceHead>,
    by: &dyn DocumentVerifier,
) -> PeerVerdict {
    // A device follows many spaces. Which one it is about is what the head says.
    let space = peer.told().space;
    let says = match peer.check(account, space, by) {
        Ok(says) => says,
        Err(refusal) => return refused(refusal),
    };
    let list = compare_place(local, says.chain(), says.place);
    let Some(ours) = local.files(space) else {
        return list;
    };
    let files = says.log.beside(&ours);
    if files == Beside::OtherHash && !mutant!("chain_peer_files_fork_is_quiet") {
        return PeerVerdict::FilesFork(Alarm::FilesFork {
            space,
            have: ours,
            got: says.log,
        });
    }
    if list != PeerVerdict::Same {
        return list;
    }
    match files {
        Beside::Same | Beside::OtherHash => PeerVerdict::Same,
        Beside::After => PeerVerdict::FilesAhead {
            ours,
            peer: says.log,
        },
        Beside::Before | Beside::EarlierRestore => PeerVerdict::PeerBehind,
        Beside::LaterRestore => PeerVerdict::RestoreNotSeen {
            peer: says.log.restores(),
            known: ours.restores(),
        },
    }
}

fn refused(why: DocumentRefusal) -> PeerVerdict {
    match why {
        DocumentRefusal::OtherList => PeerVerdict::OtherList,
        DocumentRefusal::BadSignature(_) => PeerVerdict::BadSignature,
    }
}

fn compare_place(local: &HeadPin, chain: ChainId, peer: Place) -> PeerVerdict {
    let Some(ours) = local.place(&chain) else {
        return PeerVerdict::Unpinned;
    };
    if peer.restores < local.restore_epoch() {
        return PeerVerdict::PeerBehind;
    }
    match peer.beside(&ours) {
        Beside::Same => PeerVerdict::Same,
        Beside::Before | Beside::EarlierRestore => PeerVerdict::PeerBehind,
        Beside::After => PeerVerdict::PeerAhead(Alarm::Withheld {
            chain,
            ours: ours.seq,
            peer: peer.seq,
        }),
        Beside::OtherHash => PeerVerdict::Fork(Alarm::Fork {
            chain,
            seq: ours.seq,
            have: ours.hash,
            got: peer.hash,
        }),
        Beside::LaterRestore => PeerVerdict::RestoreNotSeen {
            peer: peer.restores,
            known: ours.restores,
        },
    }
}
