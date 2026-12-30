//! The operator of a storage cluster: one root key, the map keys that it vouches for, and the records of the
//! restores that they sign.

use azlin_chain::{
    ChainId, Head, RestoreNotice, RestoreRecord, RestoreRow, RestoreRows, RestoreSig,
    RestoreSigVerifier, RestoreSigner,
};
use azlin_cluster_map::keys::{
    key_trust, Issuer, KeyRow, MapKey, MapTrust, RestoreSigRefusal, RootKey, Uses,
};
use azlin_cluster_map::names::{ClusterName, MapKeyId};
use azlin_seams::{hash48, ChainSeq, Hash48, RestoreEpoch, Stamp, VerifyError};

use crate::Fault;

/// An operator and one of his clusters.
pub struct Operator {
    root: RootKey,
    issuer: Issuer,
}

impl Operator {
    /// The operator with this number and his cluster with this name. The same number is the same root key.
    pub fn new(number: u8, cluster: &str) -> Result<Operator, Fault> {
        let root = RootKey::from_seed(&[number; 32]).map_err(Fault::at("a root key"))?;
        let cluster = ClusterName::parse(cluster).map_err(Fault::at("the name of a cluster"))?;
        let issuer = Issuer {
            root: root.id(),
            cluster,
        };
        Ok(Operator { root, issuer })
    }

    /// Whom a device believes that knows this cluster from its `azlin://` line.
    #[must_use]
    pub const fn issuer(&self) -> &Issuer {
        &self.issuer
    }

    /// A map key with the number `gen`. Another `draw` is another key with the same number.
    pub fn map_key(&self, gen: u32, draw: u8) -> Result<MapKey, Fault> {
        let mut seed = [draw; 32];
        for (to, from) in seed.iter_mut().zip(gen.to_be_bytes()) {
            *to = from;
        }
        MapKey::from_seed(gen, self.issuer, &seed).map_err(Fault::at("a map key"))
    }

    /// The word of the root key for a map key: what it may sign, from when on, and the lowest number of a key
    /// that still counts beside it.
    pub fn vouches(
        &self,
        key: &MapKey,
        uses: Uses,
        lowest: u32,
        from: i64,
    ) -> Result<KeyRow, Fault> {
        self.root
            .vouch(key, uses, lowest, from)
            .map_err(Fault::at("the word of the root key"))
    }

    /// What a device believes that has read these rows.
    #[must_use]
    pub fn trust(&self, rows: &[KeyRow]) -> MapTrust {
        key_trust(Some(&self.issuer), &[], rows)
    }
}

/// The check of a restore's signature as the storage client does it, with the map keys that a device trusts. A
/// restore names no time that the operator could not choose himself, so a key that was replaced counts no more,
/// whatever the clock says.
pub struct ByTrust(pub MapTrust);

impl RestoreSigVerifier for ByTrust {
    fn verify_signature(
        &self,
        record: &RestoreRecord,
        sig: &RestoreSig,
    ) -> Result<(), VerifyError> {
        let key = MapKeyId::from_bytes(*sig.key.as_bytes());
        self.0
            .check_restore(&key, &record.signed_bytes(), &sig.sig, i64::MAX)
            .map_err(|why| match why {
                RestoreSigRefusal::UnknownKey { .. }
                | RestoreSigRefusal::RetiredKey { .. }
                | RestoreSigRefusal::NotItsUse { .. } => VerifyError::BadKey,
                RestoreSigRefusal::BadSignature { .. } => VerifyError::BadSignature,
            })
    }
}

/// The name of a map key as a restore record writes it.
#[must_use]
pub fn name_of(key: &MapKey) -> Hash48 {
    Hash48::from_bytes(*key.public().map_key_id().bytes())
}

/// The entry with this number in one history of a list. Another `history` is another entry with the same number.
#[must_use]
pub fn head(chain: ChainId, number: u64, history: &str) -> Head {
    let text = [history.as_bytes(), &number.to_be_bytes()];
    Head {
        chain,
        seq: ChainSeq::new(number),
        hash: hash48("azlin-escalate-entry-v1", &text),
    }
}

/// A restore that nobody has signed yet: its number, the time, and how far each list goes in the copy.
/// `before` is the number of the restore in whose history the copy was made.
pub fn restore(number: u64, at: Stamp, before: u64, ends: &[Head]) -> Result<RestoreNotice, Fault> {
    let rows = ends.iter().map(|head| RestoreRow::Chain {
        head: *head,
        before: RestoreEpoch::new(before),
    });
    let rows = RestoreRows::new(rows).map_err(Fault::at("the rows of a restore"))?;
    Ok(RestoreNotice {
        record: rows
            .record(RestoreEpoch::new(number), at)
            .map_err(Fault::at("the record of a restore"))?,
        rows: rows.show(|_| true).map_err(Fault::at("the proofs"))?,
    })
}

/// The restore with the signature of this map key under it, and no other one.
pub fn signed_by(mut notice: RestoreNotice, key: &MapKey) -> Result<RestoreNotice, Fault> {
    let sig = key
        .sign_restore(&notice.record.signed_bytes())
        .map_err(Fault::at("the signature of a map key"))?;
    notice.record.signatures = vec![RestoreSig {
        by: RestoreSigner::MapKey,
        key: name_of(key),
        sig,
    }];
    Ok(notice)
}
