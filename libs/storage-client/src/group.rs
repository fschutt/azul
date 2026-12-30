//! The key with which the metadata group signs what a device decides by: the time and the heads.
//!
//! The way to it has three steps. The signed map names the identity key of the group. That one certifies a new signing key every 30 days,
//! and each credential carries the certificate of the key that signed it. So a device that has a map and its own credential knows the key,
//! and asks no server for it.
//!
//! After a change of the key the group signs with the new one, and the credential of this device still has the old one for up to twelve
//! hours. Then nothing can be checked until the device has a new credential, and [`NoGroupKey::Ended`] or a signature by another key says
//! so. That is never "the server lies".
//!
//! A storage can have several metadata groups, and each signs for its own accounts. The credential says which one is the group of this
//! account. Nothing says it for the account of somebody else, so in a storage with several groups a guest cannot check what the group of
//! his host has signed ([`NoGroupKey::GroupNotKnown`]). A device that took the keys of every group would let one that was broken into speak
//! for the accounts of all others.

use std::collections::BTreeSet;

use azlin_chain::{
    Document, DocumentVerifier, Signed, SignedEnds, SignedTime, SpaceHead, TeamHead,
};
use azlin_cluster_map::map::{ClusterMap, GroupNumbers};
use azlin_creds::{verify_cert, CertError, Certificate, Credential};
use azlin_regbase::{
    document_verifier, AccountId, AnchorSet, KeyWindow, LeaderTime, MetaGroupId, SignatureSet,
    SignerId, SignerPublic,
};
use azlin_seams::{Stamp, VerifyError};
use azul_crypto::registry::SUITE_STRONG_1024;

/// What the map says about the keys of the metadata groups.
#[derive(Clone, Debug)]
pub(crate) struct GroupKeys {
    identity: AnchorSet,
    numbers: Vec<GroupNumbers>,
    /// How many groups there are, and not how many keys: a group that got a new identity key has two for a while.
    groups: usize,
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
    /// The storage has several metadata groups, and this device does not know which one signs for the account of somebody else.
    #[error("this device does not know which part of the storage answers for that account")]
    GroupNotKnown,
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
                ..AnchorSet::empty()
            },
            numbers: map.key_numbers.clone(),
            groups: map
                .groups
                .iter()
                .map(|key| key.group)
                .collect::<BTreeSet<_>>()
                .len(),
        }
    }

    /// The key of the group that signed this credential, for the account of the credential.
    pub(crate) fn of_credential(&self, credential: &Credential) -> Result<GroupKey, NoGroupKey> {
        self.certified(credential.certificate(), credential.claims().account)
    }

    /// The key that this certificate names, when the map vouches for it. `account` is the one of this device.
    pub(crate) fn certified(
        &self,
        certificate: &Certificate,
        account: AccountId,
    ) -> Result<GroupKey, NoGroupKey> {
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
            signs_for: if self.groups == 1 {
                SignsFor::Everybody
            } else {
                SignsFor::Only(account)
            },
        })
    }
}

/// Whose documents a group signs, as far as this device knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SignsFor {
    /// It is the only group of the storage.
    Everybody,
    /// It has the account of this device. Which group has another account is not known here.
    Only(AccountId),
}

/// The key of one metadata group, for whom an identity key of the map vouches.
#[derive(Clone, Debug)]
pub(crate) struct GroupKey {
    group: MetaGroupId,
    id: SignerId,
    public: SignerPublic,
    from: Stamp,
    until: Stamp,
    signs_for: SignsFor,
}

impl GroupKey {
    /// Whether a document names this key as its signer. When it does not, the key of this device is an old one, or the document is of
    /// another group. A new credential shows which.
    pub(crate) fn is_named_by<T>(&self, document: &Signed<T>) -> bool {
        document.signer() == self.id
    }

    /// The group whose key it is.
    pub(crate) fn group(&self) -> MetaGroupId {
        self.group
    }

    /// Whether this is the group of that account.
    pub(crate) fn signs_for(&self, account: AccountId) -> Result<(), NoGroupKey> {
        match self.signs_for {
            SignsFor::Everybody => Ok(()),
            SignsFor::Only(own) if own == account => Ok(()),
            SignsFor::Only(_) => Err(NoGroupKey::GroupNotKnown),
        }
    }

    /// The same for a document about an account.
    fn check_of<T: Document>(
        &self,
        document: &Signed<T>,
        account: AccountId,
    ) -> Result<(), VerifyError> {
        self.signs_for(account).map_err(|_| VerifyError::BadKey)?;
        self.check(document)
    }

    fn check<T: Document>(&self, document: &Signed<T>) -> Result<(), VerifyError> {
        if !self.is_named_by(document) {
            return Err(VerifyError::BadKey);
        }
        // Somebody who stole an old key signs nothing outside of its time.
        let at = document.told().signed_at();
        if at < self.from || at >= self.until {
            return Err(VerifyError::BadSignature);
        }
        let signatures =
            SignatureSet::from_bytes(document.signatures()).map_err(|_| VerifyError::Malformed)?;
        self.public
            .check(&document_verifier(), &document.signed_bytes(), &signatures)
    }
}

impl DocumentVerifier for GroupKey {
    fn verify_team_head(&self, head: &Signed<TeamHead>) -> Result<(), VerifyError> {
        self.check_of(head, head.told().account)
    }

    fn verify_space_head(&self, head: &Signed<SpaceHead>) -> Result<(), VerifyError> {
        self.check_of(head, head.told().account)
    }

    fn verify_time(&self, time: &Signed<SignedTime>) -> Result<(), VerifyError> {
        if time.told().group != self.group {
            return Err(VerifyError::BadKey);
        }
        self.check(time)
    }

    fn verify_ends(&self, ends: &Signed<SignedEnds>) -> Result<(), VerifyError> {
        self.check_of(ends, ends.told().account)
    }
}

#[cfg(test)]
#[path = "group_test.rs"]
pub(crate) mod tests;
