//! The way of a restore between the storage and a device: from `azlin_chain::RestoreNotice` to the document that is sent, [`SignedRestore`], and back.
//! Only the form changes. What a device has read counts after `azlin_chain::verify_record` and not before.
//!
//! The one who sends it takes the rows of one space with `RestoreRows::show`, then `SignedRestore::try_from`. The one who reads it takes
//! [`crate::head::Header::decode`], then `RestoreNotice::from`.

use azlin_chain::{
    ChainId, ChainKind, Head, LogEnd, RestoreNotice, RestoreRecord, RestoreRow, RestoreSig,
    RestoreSigner, ShownRow,
};
use azlin_merkle::{Hash, LeafIndex, TreeSize};
use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_seams::{RestoreEpoch, Stamp};

use crate::{
    ids::{HeadNumber, TreeHash},
    limits::TIME_MOST,
    values::{List, Signatures, TreePlace, TreeRows},
    verbs::{RestoreOf, RestoreSigned, RestoredRow, SignedRestore, Survived},
};

/// Why a restore cannot be sent. Each of them is a fault of the program that made it, and no device would take such a restore.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotSendable {
    #[error("no key that signs the map has signed the restore")]
    NoMapKey,
    #[error("too many keys have signed the restore")]
    TooManySigners,
    #[error("a signature of the restore is empty or too long")]
    Signature,
    #[error("the restore was shown with the rows of more than one space")]
    TooManyRows,
    #[error("the tree of the restore is not made with SHA-384")]
    WeakTree,
    #[error("a row has a place or a proof that no tree has")]
    Proof,
    #[error("the time of the restore lies after the year 9999")]
    Time,
}

// ---- what a device reads ----

impl From<SignedRestore> for RestoreNotice {
    fn from(sent: SignedRestore) -> RestoreNotice {
        let signed = sent.signed.into_vec();
        let shown = sent.shown.into_vec();
        RestoreNotice {
            record: RestoreRecord {
                epoch: sent.number,
                at: Stamp::from_secs(sent.time.as_secs()),
                of: sent.of.into(),
                rows: TreeSize(sent.rows.get()),
                root: sent.root.into(),
                signatures: signed.into_iter().map(RestoreSig::from).collect(),
            },
            rows: shown.into_iter().map(ShownRow::from).collect(),
        }
    }
}

impl From<RestoreOf> for azlin_chain::RestoreOf {
    fn from(sent: RestoreOf) -> azlin_chain::RestoreOf {
        match sent {
            RestoreOf::Storage => azlin_chain::RestoreOf::Storage,
            RestoreOf::Space { space } => azlin_chain::RestoreOf::Space { space },
        }
    }
}

impl From<RestoreSigned> for RestoreSig {
    fn from(sent: RestoreSigned) -> RestoreSig {
        RestoreSig {
            by: RestoreSigner::MapKey,
            key: sent.key,
            sig: sent.signatures.as_bytes().to_vec(),
        }
    }
}

impl From<RestoredRow> for ShownRow {
    fn from(sent: RestoredRow) -> ShownRow {
        ShownRow {
            row: row_of(sent.row, sent.before),
            index: LeafIndex(sent.place.get()),
            path: sent.path.into_vec().into_iter().map(Hash::from).collect(),
        }
    }
}

/// `before` is signed together with the row, so the two come out of one message.
fn row_of(sent: Survived, before: RestoreEpoch) -> RestoreRow {
    match sent {
        Survived::TeamLog { account, seq, hash } => RestoreRow::Chain {
            head: Head {
                chain: ChainId::team_log(account),
                seq,
                hash,
            },
            before,
        },
        Survived::SpaceChain { space, seq, hash } => RestoreRow::Chain {
            head: Head {
                chain: ChainId::space(space),
                seq,
                hash,
            },
            before,
        },
        Survived::SpaceLog {
            space,
            number,
            hash,
        } => RestoreRow::Log {
            space,
            end: LogEnd::Entry {
                number: number.non_zero(),
                hash,
            },
            before,
        },
        Survived::EmptyLog { space } => RestoreRow::Log {
            space,
            end: LogEnd::Empty,
            before,
        },
    }
}

impl From<TreeHash> for Hash {
    fn from(sent: TreeHash) -> Hash {
        Hash::from(*sent.as_bytes())
    }
}

// ---- what the storage sends ----

/// Signatures of the metadata group are left out: a device does not count them, and whoever holds the servers can make them.
impl TryFrom<RestoreNotice> for SignedRestore {
    type Error = NotSendable;

    fn try_from(notice: RestoreNotice) -> Result<SignedRestore, NotSendable> {
        let RestoreNotice { record, rows } = notice;
        let signed = record
            .signatures
            .into_iter()
            .filter_map(|one| match one.by {
                RestoreSigner::Group => None,
                RestoreSigner::MapKey => Some(sendable(one)),
            })
            .collect::<Result<Vec<_>, _>>()?;
        if signed.is_empty() {
            return Err(NotSendable::NoMapKey);
        }
        let shown = rows
            .into_iter()
            .map(RestoredRow::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        if record.at.as_secs() > TIME_MOST {
            return Err(NotSendable::Time);
        }
        Ok(SignedRestore {
            number: record.epoch,
            time: LeaderTime::from_secs(record.at.as_secs()),
            of: record.of.into(),
            rows: TreeRows::new(record.rows.0).ok_or(NotSendable::Proof)?,
            root: record.root.try_into()?,
            signed: List::new(signed).ok_or(NotSendable::TooManySigners)?,
            shown: List::new(shown).ok_or(NotSendable::TooManyRows)?,
        })
    }
}

impl From<azlin_chain::RestoreOf> for RestoreOf {
    fn from(of: azlin_chain::RestoreOf) -> RestoreOf {
        match of {
            azlin_chain::RestoreOf::Storage => RestoreOf::Storage,
            azlin_chain::RestoreOf::Space { space } => RestoreOf::Space { space },
        }
    }
}

fn sendable(one: RestoreSig) -> Result<RestoreSigned, NotSendable> {
    Ok(RestoreSigned {
        key: one.key,
        signatures: Signatures::new(one.sig).ok_or(NotSendable::Signature)?,
    })
}

impl TryFrom<ShownRow> for RestoredRow {
    type Error = NotSendable;

    fn try_from(shown: ShownRow) -> Result<RestoredRow, NotSendable> {
        let path = shown
            .path
            .into_iter()
            .map(TreeHash::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(RestoredRow {
            before: shown.row.before(),
            row: shown.row.into(),
            place: TreePlace::new(shown.index.0).ok_or(NotSendable::Proof)?,
            path: List::new(path).ok_or(NotSendable::Proof)?,
        })
    }
}

/// The number `before` is lost here. It travels beside the row, in [`RestoredRow::before`].
impl From<RestoreRow> for Survived {
    fn from(row: RestoreRow) -> Survived {
        match row {
            RestoreRow::Chain {
                head: Head { chain, seq, hash },
                ..
            } => match chain.kind {
                ChainKind::TeamLog => Survived::TeamLog {
                    account: AccountId::from_bytes(chain.id),
                    seq,
                    hash,
                },
                ChainKind::Space => Survived::SpaceChain {
                    space: SpaceId::from_bytes(chain.id),
                    seq,
                    hash,
                },
            },
            RestoreRow::Log { space, end, .. } => match end {
                LogEnd::Empty => Survived::EmptyLog { space },
                LogEnd::Entry { number, hash } => Survived::SpaceLog {
                    space,
                    number: HeadNumber::of(number),
                    hash,
                },
            },
        }
    }
}

impl TryFrom<Hash> for TreeHash {
    type Error = NotSendable;

    /// A hash of SHA-256 has 32 bytes and is refused.
    fn try_from(hash: Hash) -> Result<TreeHash, NotSendable> {
        <[u8; 48]>::try_from(hash.as_bytes())
            .map(TreeHash::from_bytes)
            .map_err(|_| NotSendable::WeakTree)
    }
}
