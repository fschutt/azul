//! The metadata group of the storage: what it signs, and how a device comes to know its key.

use azlin_chain::{Document, Signed, SpaceHead, SpaceLog, TimeAnswer, TimeQuestion, TimeQuestions};
use azlin_cluster_map::{
    keys::PublicKeys,
    map::{ClusterMap, GroupKey, GroupNumbers, KeyNumbers},
};
use azlin_creds::{
    certify, Canonical, Certificate, Credential, CredentialClaims, Holder, SeedSigner, Signer,
};
use azlin_merkle::LeafIndex;
use azlin_regbase::{
    CredentialNonce, DocumentKey, KeyEpoch, MemberId, MetaGroupId, Place, PolicyEpoch, SignerId,
};
use azlin_seams::{hash48, AccountId, ChainSeq, RestoreEpoch, SpaceId, Span, Stamp};
use azlin_wire::values::CertificateBytes;

use super::person::{Random, ACCOUNT, DEVICE};

/// The time of the storage.
pub const NOW: Stamp = Stamp::from_secs(1_800_000_000);

/// The number of the key that signs.
const KEY: u32 = 3;

pub fn later(by: Span) -> Stamp {
    NOW.checked_add(by).expect("a time")
}

pub fn earlier(by: Span) -> Stamp {
    NOW.checked_sub(by).expect("a time")
}

pub struct Group {
    /// The key that the map names. It vouches for the one that signs.
    identity: SeedSigner,
    signs: DocumentKey,
    certificate: Certificate,
}

impl Default for Group {
    fn default() -> Group {
        let identity = SeedSigner::generate(&mut Random).unwrap();
        let signs = DocumentKey::generate(&mut Random).unwrap();
        let certificate = certify(
            &identity,
            MetaGroupId::new(0),
            KeyEpoch::new(KEY),
            signs.public().clone(),
            earlier(Span::days(10)),
            later(Span::days(20)),
            &mut Random,
        );
        Group {
            identity,
            signs,
            certificate: certificate.unwrap(),
        }
    }
}

impl Group {
    /// Writes the key of this group into a map.
    pub fn stands_in(&self, map: &mut ClusterMap) {
        map.groups = vec![GroupKey {
            group: 0,
            key: PublicKeys::from_bytes(self.identity.public().keys()).unwrap(),
            from: 0,
            until: None,
        }];
        map.key_numbers = vec![GroupNumbers {
            group: 0,
            identity: KeyNumbers {
                given_out: 1,
                signs_from: 1,
            },
            credential: KeyNumbers {
                given_out: KEY,
                signs_from: KEY,
            },
        }];
    }

    pub fn sign<T: Document>(&self, says: T) -> Signed<T> {
        let text = says.text().unwrap();
        let signatures = self.signs.sign(&T::DOMAIN, &text, &mut Random).unwrap();
        let signer = self.signs.public().id();
        Signed::new(says, signer, signatures.as_bytes().to_vec()).unwrap()
    }

    /// The answer to a device that asks for the time.
    pub fn says_time(&self, question: &TimeQuestion, time: Stamp) -> TimeAnswer {
        let questions = TimeQuestions::new([question]).unwrap();
        let signed = self.sign(questions.time(self.certificate.group, time));
        questions.answer(LeafIndex(0), &signed).unwrap()
    }

    /// The head of a space, as this group signs it at that time.
    pub fn says_head(&self, space: SpaceId, log: SpaceLog, signed: Stamp) -> Signed<SpaceHead> {
        self.sign(SpaceHead {
            account: ACCOUNT,
            space,
            place: first_entry(),
            times: hash48("azlin-test-v1", &[b"the times"]),
            log,
            signed,
        })
    }

    /// The certificate of the key that signs, as it stands in the proof that a right has ended.
    pub fn certificate(&self) -> CertificateBytes {
        CertificateBytes::new(self.certificate.encode().unwrap()).unwrap()
    }

    /// A credential for the device of the test, whose key has this name. Two of them are never the same.
    pub fn credential(&self, key: SignerId) -> Vec<u8> {
        self.credential_of(ACCOUNT, key)
    }

    pub fn credential_of(&self, account: AccountId, key: SignerId) -> Vec<u8> {
        let claims = CredentialClaims {
            account,
            member: MemberId::from_bytes([3; 16]),
            device: Some(DEVICE),
            policy_epoch: PolicyEpoch::new(1),
            scopes: None,
            issued_at: NOW,
            expires_at: later(Span::hours(12)),
            key_epoch: self.certificate.epoch,
            nonce: CredentialNonce::generate(&mut Random).unwrap(),
            sso: None,
            holder: Holder::Key(key),
            hardware: None,
            place: first_entry(),
        };
        let text = claims.canonical_bytes().unwrap();
        let domain = CredentialClaims::DOMAIN;
        let signature = self.signs.sign(&domain, &text, &mut Random).unwrap();
        let credential = Credential::from_parts(claims, self.certificate.clone(), signature);
        credential.unwrap().encode().unwrap()
    }
}

/// The first entry of a signed list.
pub fn first_entry() -> Place {
    Place {
        seq: ChainSeq::new(1),
        hash: hash48("azlin-test-v1", &[b"the first entry"]),
        restores: RestoreEpoch::ZERO,
    }
}
