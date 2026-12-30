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
//! Whoever is out of the account gets no new credential. So the proof that a right has ended brings the certificate of the key that signed it
//! ([`GroupKeys::of_a_proof`]). Example: Anna's laptop lay in a drawer for two months, and Carl has taken it out. It still learns that it was Carl.
//!
//! A storage can have several metadata groups, and each signs for its own accounts. The credential says which one is the group of this
//! account. Nothing says it for the account of somebody else, so in a storage with several groups a guest cannot check what the group of
//! his host has signed ([`NoGroupKey::GroupNotKnown`]). A device that took the keys of every group would let one that was broken into speak
//! for the accounts of all others.

use std::collections::BTreeSet;

use azlin_chain::{CredentialKey, DocumentVerifier, GroupsOfMap, Signed};
use azlin_cluster_map::map::{ClusterMap, GroupNumbers};
use azlin_creds::{verify_cert, verify_given_out, CertError, Certificate, Credential};
use azlin_regbase::{
    document_verifier, AccountId, AnchorSet, KeyWindow, LeaderTime, MetaGroupId, SignerId,
    SignerPublic,
};
use azlin_session::{Issuers, NotGivenOut};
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
    /// The certificate that came with a proof cannot be read.
    #[error("the certificate of the storage cannot be read")]
    NoCertificate,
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

/// The account of this device, and the metadata group that has it. Its credential says both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Home {
    pub(crate) account: AccountId,
    pub(crate) group: MetaGroupId,
}

impl Home {
    pub(crate) fn of(credential: &Credential) -> Home {
        Home {
            account: credential.claims().account,
            group: credential.certificate().group,
        }
    }
}

impl GroupKeys {
    /// Those of a device that has no map. Nobody vouches for any key.
    pub(crate) fn nobody() -> GroupKeys {
        GroupKeys {
            identity: AnchorSet::empty(),
            numbers: Vec::new(),
            groups: 0,
        }
    }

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

    /// The key that signed a proof about `account`, by the certificate that a server has sent with it. When the storage has several groups, it has to
    /// be the one that gave this device its credential. Otherwise a group that was broken into could speak for the accounts of all others.
    pub(crate) fn of_a_proof(
        &self,
        certificate: &Certificate,
        home: Home,
        account: AccountId,
    ) -> Result<GroupKey, NoGroupKey> {
        let key = self.certified(certificate, home.account)?;
        key.signs_for(account)?;
        if self.groups == 1 || key.group == home.group {
            Ok(key)
        } else {
            Err(NoGroupKey::GroupNotKnown)
        }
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
            key: CredentialKey {
                public: certificate.cred_pub.clone(),
                from: certificate.not_before,
                until: certificate.not_after,
            },
            signs_for: if self.groups == 1 {
                SignsFor::Everybody
            } else {
                SignsFor::Only(account)
            },
        })
    }
}

impl Issuers for GroupKeys {
    fn gave_out(&self, credential: &Credential) -> Result<(), NotGivenOut> {
        self.of_credential(credential).map_err(|_| NotGivenOut)?;
        verify_given_out(credential, &self.identity).map_err(|_| NotGivenOut)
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
    key: CredentialKey,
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

    /// Checks a document of the storage with this key: who signed it, when, and whether the signature is right.
    pub(crate) fn checks<T>(&self, check: impl FnOnce(DocumentVerifier<'_>) -> T) -> T {
        check(DocumentVerifier {
            groups: self,
            signatures: &document_verifier(),
        })
    }
}

impl GroupsOfMap for GroupKey {
    fn group_of(&self, account: &AccountId) -> Option<MetaGroupId> {
        self.signs_for(*account).is_ok().then_some(self.group)
    }

    fn keys_of(&self, group: MetaGroupId) -> &[CredentialKey] {
        if group == self.group {
            std::slice::from_ref(&self.key)
        } else {
            &[]
        }
    }
}

#[cfg(test)]
#[path = "group_test.rs"]
pub(crate) mod tests;
