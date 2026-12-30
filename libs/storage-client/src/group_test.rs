use azlin_chain::{
    Document, DocumentVerifier, LastEntry, Signed, SignedTime, SpaceHead, SpaceLog, TeamHead,
};
use azlin_cluster_map::{
    fixture,
    keys::PublicKeys,
    map::{ClusterMap, GroupKey, GroupNumbers, KeyNumbers, Rule},
};
use azlin_creds::{certify, CertError, Certificate, SeedSigner, Signer};
use azlin_merkle::TreeSize;
use azlin_regbase::{AccountId, DocumentKey, KeyEpoch, MetaGroupId, Place};
use azlin_seams::{
    hash48, ChainSeq, Entropy, EntropyError, Hash48, RestoreEpoch, SpaceId, Span, Stamp,
    VerifyError,
};
use azul_crypto::{rng::OsRng, Rng};

use super::{GroupKeys, NoGroupKey};

pub(crate) const NOW: Stamp = Stamp::from_secs(1_830_000_000);
pub(crate) const GROUP: MetaGroupId = MetaGroupId::new(0);

struct Random;

impl Entropy for Random {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        OsRng.fill(out).map_err(|_| EntropyError::Os)
    }
}

/// The identity key of the group and the key that signs, with the certificate of the first for the second.
pub(crate) struct Group {
    identity: SeedSigner,
    signs: DocumentKey,
    certificate: Certificate,
}

impl Group {
    pub(crate) fn new(group: MetaGroupId, number: u32) -> Group {
        let identity = SeedSigner::generate(&mut Random).unwrap();
        let signs = DocumentKey::generate(&mut Random).unwrap();
        let certificate = certify(
            &identity,
            group,
            KeyEpoch::new(number),
            signs.public().clone(),
            NOW.checked_sub(Span::days(10)).unwrap(),
            NOW.checked_add(Span::days(20)).unwrap(),
            &mut Random,
        );
        Group {
            identity,
            signs,
            certificate: certificate.unwrap(),
        }
    }

    /// The map that names the identity key of this group. The keys that sign count from `signs_from` on.
    fn map(&self, signs_from: u32) -> ClusterMap {
        let mut map = fixture::first(fixture::CLUSTER, Rule::ONE_SERVER, 0);
        map.groups.push(GroupKey {
            group: 0,
            key: PublicKeys::from_bytes(self.identity.public().keys()).unwrap(),
            from: 0,
            until: None,
        });
        map.key_numbers = vec![GroupNumbers {
            group: 0,
            identity: KeyNumbers {
                given_out: 1,
                signs_from: 1,
            },
            credential: KeyNumbers {
                given_out: 9,
                signs_from,
            },
        }];
        map
    }

    /// The key of this group, as a device with the right map knows it.
    pub(crate) fn key(&self) -> super::GroupKey {
        let number = self.certificate.epoch.get();
        GroupKeys::of(&self.map(number))
            .certified(&self.certificate)
            .unwrap()
    }

    pub(crate) fn sign<T: Document>(&self, says: T) -> Signed<T> {
        let text = says.text().unwrap();
        let signatures = self.signs.sign(&T::DOMAIN, &text, &mut Random).unwrap();
        Signed {
            says,
            signer: self.signs.public().id(),
            signatures: signatures.as_bytes().to_vec(),
        }
    }
}

fn hash(text: &str) -> Hash48 {
    hash48("azlin-test-v1", &[text.as_bytes()])
}

fn place(seq: u64) -> Place {
    Place {
        seq: ChainSeq::new(seq),
        hash: hash("entry"),
        restores: RestoreEpoch::new(0),
    }
}

fn time(group: MetaGroupId, time: Stamp) -> SignedTime {
    SignedTime {
        group,
        time,
        rows: TreeSize(1),
        root: hash("root"),
    }
}

fn team_head(signed: Stamp) -> TeamHead {
    TeamHead {
        account: AccountId::from_bytes([1; 16]),
        place: place(7),
        state: hash("state"),
        signed,
    }
}

fn space_head(signed: Stamp) -> SpaceHead {
    SpaceHead {
        account: AccountId::from_bytes([1; 16]),
        space: SpaceId::from_bytes([2; 16]),
        place: place(3),
        log: SpaceLog::At {
            entry: LastEntry {
                number: std::num::NonZeroU64::MIN,
                hash: hash("files"),
            },
            restores: RestoreEpoch::new(0),
        },
        signed,
    }
}

#[test]
fn what_the_group_signed_counts() {
    let group = Group::new(GROUP, 3);
    let key = group.key();
    assert_eq!(key.verify_time(&group.sign(time(GROUP, NOW))), Ok(()));
    assert_eq!(key.verify_team_head(&group.sign(team_head(NOW))), Ok(()));
    assert_eq!(key.verify_space_head(&group.sign(space_head(NOW))), Ok(()));
}

/// Each document that a server changes, takes from another group or signs itself.
#[test]
fn nobody_else_signs_for_the_group() {
    let group = Group::new(GROUP, 3);
    let key = group.key();

    // Said again with another content.
    let mut head = group.sign(team_head(NOW));
    head.says.place = place(6);
    let bad = Err(VerifyError::BadSignature);
    assert_eq!(key.verify_team_head(&head), bad);
    // The head of the team, handed over as the time. The signature is over the name of the document too.
    let head = group.sign(team_head(NOW));
    let other = Signed {
        says: time(GROUP, NOW),
        signer: head.signer,
        signatures: head.signatures,
    };
    assert_eq!(key.verify_time(&other), bad);
    // Another key, under its own name and under the name of ours.
    let stranger = Group::new(GROUP, 3);
    let mut forged = stranger.sign(team_head(NOW));
    assert_eq!(key.verify_team_head(&forged), Err(VerifyError::BadKey));
    forged.signer = group.signs.public().id();
    assert_eq!(key.verify_team_head(&forged), bad);
    // The time of another group.
    let of_another = group.sign(time(MetaGroupId::new(1), NOW));
    assert_eq!(key.verify_time(&of_another), Err(VerifyError::BadKey));
    // A key that was stolen after its time.
    let late = NOW.checked_add(Span::days(20)).unwrap();
    assert_eq!(key.verify_team_head(&group.sign(team_head(late))), bad);
    let early = NOW.checked_sub(Span::days(11)).unwrap();
    assert_eq!(key.verify_space_head(&group.sign(space_head(early))), bad);
}

/// The server hands out a certificate that no key of the map has signed, or one for a key that the map has ended.
#[test]
fn only_a_key_for_which_the_map_vouches_is_one() {
    let group = Group::new(GROUP, 3);
    let stranger = Group::new(GROUP, 3);
    let keys = GroupKeys::of(&group.map(3));
    let certified = |certificate| keys.certified(certificate).map(|_| ()).unwrap_err();
    let unknown = NoGroupKey::NotCertified(CertError::UnknownIdentity);
    assert_eq!(certified(&stranger.certificate), unknown);
    // The key of the stranger, with the name of ours as the one who vouches.
    let forged = Certificate {
        cred_pub: stranger.certificate.cred_pub.clone(),
        ..group.certificate.clone()
    };
    let bad = NoGroupKey::NotCertified(CertError::BadSignature);
    assert_eq!(certified(&forged), bad);
    let other = Group::new(MetaGroupId::new(1), 3);
    assert_eq!(certified(&other.certificate), unknown);

    // Key 3 was stolen, and the map says that keys sign from 4 on.
    let ended = GroupKeys::of(&group.map(4)).certified(&group.certificate);
    assert_eq!(ended.map(|_| ()), Err(NoGroupKey::Ended));
    // A map that has no numbers for this group.
    let mut map = group.map(3);
    map.key_numbers.clear();
    let none = GroupKeys::of(&map).certified(&group.certificate);
    assert_eq!(none.map(|_| ()), Err(NoGroupKey::Ended));
}
