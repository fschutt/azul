//! The key with which the metadata group signs what a device decides by: the time and the heads.
//!
//! The way to it has three steps. The signed map names the identity key of the group. That one certifies a new signing key every 30 days,
//! and each credential carries the certificate of the key that signed it. So a device that has a map and its own credential knows the key,
//! and asks no server for it.
//!
//! After a change of the key the group signs with the new one, and the credential of this device still has the old one for up to twelve
//! hours. Then nothing can be checked until the device has a new credential, and [`NoGroupKey::Ended`] or a signature by another key says
//! so. That is never "the server lies".

use azlin_chain::{
    Document, DocumentVerifier, Signed, SignedEnds, SignedTime, SpaceHead, TeamHead,
};
use azlin_cluster_map::map::{ClusterMap, GroupNumbers};
use azlin_creds::{verify_cert, CertError, Certificate};
use azlin_regbase::{
    document_verifier, AnchorSet, KeyWindow, LeaderTime, MetaGroupId, SignatureSet, SignerId,
    SignerPublic,
};
use azlin_seams::{Stamp, VerifyError};
use azul_crypto::registry::SUITE_STRONG_1024;

/// What the map says about the keys of the metadata groups.
#[derive(Clone, Debug)]
pub(crate) struct GroupKeys {
    identity: AnchorSet,
    numbers: Vec<GroupNumbers>,
}

/// Why the signature of the metadata group cannot be checked now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoGroupKey {
    /// There is no map yet, and it names the key that vouches for all others.
    #[error("this device has no list of the storage servers yet")]
    NoMap,
    /// The client speaks for nobody, or its credential cannot be read.
    #[error("this device has no credential that can be read")]
    NoCredential,
    /// No key that the map names has signed the certificate in the credential.
    #[error("nobody vouches for the key of the storage: {0}")]
    NotCertified(CertError),
    /// The map says that this key signs nothing any more. A new credential has the certificate of the next one.
    #[error("the key of the storage has changed, and this device needs a new credential")]
    Ended,
}

impl GroupKeys {
    pub(crate) fn of(map: &ClusterMap) -> GroupKeys {
        let at = |seconds: i64| LeaderTime::from_secs(u64::try_from(seconds).unwrap_or(0));
        // Two keys with one number, or one that cannot be read, vouch for nobody: a certificate finds no signer then.
        let window = |key: &azlin_cluster_map::map::GroupKey| {
            let public = SignerPublic::new(SUITE_STRONG_1024, &key.key.to_bytes()).ok()?;
            let window = KeyWindow {
                public,
                not_before: at(key.from),
                not_after: key.until.map(at),
                revoked_from: None,
            };
            Some((MetaGroupId::new(key.group), window))
        };
        GroupKeys {
            identity: AnchorSet {
                identity: map.groups.iter().filter_map(window).collect(),
                map_epoch: map.epoch,
                ..AnchorSet::empty()
            },
            numbers: map.key_numbers.clone(),
        }
    }

    /// The key that this certificate names, when the map vouches for it.
    pub(crate) fn certified(&self, certificate: &Certificate) -> Result<GroupKey, NoGroupKey> {
        verify_cert(certificate, &self.identity).map_err(NoGroupKey::NotCertified)?;
        let group = certificate.group;
        let mut numbers = self.numbers.iter();
        let numbers = numbers.find(|numbers| numbers.group == group.get());
        // A group without numbers is none of this storage, and its key signs nothing here.
        let signs = numbers.is_some_and(|of| certificate.epoch.get() >= of.credential.signs_from);
        if !signs {
            return Err(NoGroupKey::Ended);
        }
        Ok(GroupKey {
            group,
            id: certificate.cred_pub.id(),
            public: certificate.cred_pub.clone(),
            from: certificate.not_before,
            until: certificate.not_after,
        })
    }
}

/// The key of one metadata group, for whom an identity key of the map vouches.
#[derive(Clone, Debug)]
pub(crate) struct GroupKey {
    group: MetaGroupId,
    id: SignerId,
    public: SignerPublic,
    from: Stamp,
    until: Stamp,
}

impl GroupKey {
    /// Whether a document names this key as its signer. When it does not, the key of this device is an old one, or the document is of
    /// another group. A new credential shows which.
    pub(crate) fn is_named_by<T>(&self, document: &Signed<T>) -> bool {
        document.signer == self.id
    }

    fn check<T: Document>(&self, document: &Signed<T>, at: Stamp) -> Result<(), VerifyError> {
        if !self.is_named_by(document) {
            return Err(VerifyError::BadKey);
        }
        // Somebody who stole an old key signs nothing outside of its time.
        if at < self.from || at >= self.until {
            return Err(VerifyError::BadSignature);
        }
        let malformed = |_| VerifyError::Malformed;
        let bytes = document
            .signed_bytes()
            .map_err(|_| VerifyError::Malformed)?;
        let signatures = SignatureSet::from_bytes(&document.signatures).map_err(malformed)?;
        self.public.check(&document_verifier(), &bytes, &signatures)
    }
}

impl DocumentVerifier for GroupKey {
    fn verify_team_head(&self, head: &Signed<TeamHead>) -> Result<(), VerifyError> {
        self.check(head, head.says.signed)
    }

    fn verify_space_head(&self, head: &Signed<SpaceHead>) -> Result<(), VerifyError> {
        self.check(head, head.says.signed)
    }

    fn verify_time(&self, time: &Signed<SignedTime>) -> Result<(), VerifyError> {
        if time.says.group != self.group {
            return Err(VerifyError::BadKey);
        }
        self.check(time, time.says.time)
    }

    fn verify_ends(&self, ends: &Signed<SignedEnds>) -> Result<(), VerifyError> {
        self.check(ends, ends.says.at)
    }
}

#[cfg(test)]
#[path = "group_test.rs"]
pub(crate) mod tests;
