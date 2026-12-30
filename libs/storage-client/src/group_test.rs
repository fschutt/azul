use azlin_chain::{
    Document, DocumentVerifier, GroupTime, LastEntry, Signed, SignedEnds, SignedTime, SpaceHead,
    SpaceLog, TeamHead, TimeQuestion, TimeQuestions,
};
use azlin_cluster_map::{
    fixture,
    keys::PublicKeys,
    map::{ClusterMap, GroupKey, GroupNumbers, KeyNumbers, Rule},
};
use azlin_creds::{certify, CertError, Certificate, SeedSigner, Signer};
use azlin_merkle::{LeafIndex, TreeSize};
use azlin_regbase::{AccountId, DocumentKey, KeyEpoch, MetaGroupId, Place};
use azlin_seams::{
    hash48, ChainSeq, Entropy, EntropyError, Hash48, RestoreEpoch, SpaceId, Span, Stamp,
    VerifyError,
};
use azul_crypto::{rng::OsRng, Rng};

use super::{GroupKeys, NoGroupKey};

pub(crate) const NOW: Stamp = Stamp::from_secs(1_830_000_000);
pub(crate) const GROUP: MetaGroupId = MetaGroupId::new(0);
/// The account of this device.
pub(crate) const ACCOUNT: AccountId = AccountId::from_bytes([1; 16]);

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
            group: self.certificate.group.get(),
            key: PublicKeys::from_bytes(self.identity.public().keys()).unwrap(),
            from: 0,
            until: None,
        });
        map.key_numbers = vec![GroupNumbers {
            group: self.certificate.group.get(),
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
            .certified(&self.certificate, ACCOUNT)
            .unwrap()
    }

    /// What this group says to a device that asks for the time.
    pub(crate) fn says_time(&self, time: Stamp) -> GroupTime {
        let question = TimeQuestion::from_bytes([7; TimeQuestion::LEN]);
        let questions = TimeQuestions::new([&question]).unwrap();
        let signed = self.sign(questions.time(self.certificate.group, time));
        let answer = questions.answer(LeafIndex(0), &signed).unwrap();
        answer
            .check(&question, self.certificate.group, None, &self.key())
            .unwrap()
    }

    pub(crate) fn sign<T: Document>(&self, says: T) -> Signed<T> {
        let text = says.text().unwrap();
        let signatures = self.signs.sign(&T::DOMAIN, &text, &mut Random).unwrap();
        let signer = self.signs.public().id();
        Signed::new(says, signer, signatures.as_bytes().to_vec()).unwrap()
    }
}

/// The same signature under something else.
pub(crate) fn changed<T: Document>(signed: &Signed<impl Document>, says: T) -> Signed<T> {
    Signed::new(says, signed.signer(), signed.signatures().to_vec()).unwrap()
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

pub(crate) fn team_head(signed: Stamp) -> TeamHead {
    TeamHead {
        account: ACCOUNT,
        place: place(7),
        state: hash("state"),
        signed,
    }
}

fn space_head(signed: Stamp) -> SpaceHead {
    SpaceHead {
        account: ACCOUNT,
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
    let head = group.sign(team_head(NOW));
    let bad = Err(VerifyError::BadSignature);
    let other = TeamHead {
        place: place(6),
        ..team_head(NOW)
    };
    assert_eq!(key.verify_team_head(&changed(&head, other)), bad);
    // The head of the team, handed over as the time. The signature is over the name of the document too.
    assert_eq!(key.verify_time(&changed(&head, time(GROUP, NOW))), bad);
    // Another key, under its own name and under the name of ours.
    let stranger = Group::new(GROUP, 3);
    let forged = stranger.sign(team_head(NOW));
    assert_eq!(key.verify_team_head(&forged), Err(VerifyError::BadKey));
    let signer = group.signs.public().id();
    let signatures = forged.signatures().to_vec();
    let forged = Signed::new(team_head(NOW), signer, signatures).unwrap();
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
    let certified = |certificate| {
        let key = keys.certified(certificate, ACCOUNT);
        key.map(|_| ()).unwrap_err()
    };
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
    let ended = GroupKeys::of(&group.map(4)).certified(&group.certificate, ACCOUNT);
    assert_eq!(ended.map(|_| ()), Err(NoGroupKey::Ended));
    // A map that has no numbers for this group.
    let mut map = group.map(3);
    map.key_numbers.clear();
    let none = GroupKeys::of(&map).certified(&group.certificate, ACCOUNT);
    assert_eq!(none.map(|_| ()), Err(NoGroupKey::Ended));
}

/// A storage has two metadata groups, and somebody has broken into the one of Anna's account. It signs a head for the account of Bob,
/// whose group is the other one. Anna is a guest there, and her device takes no word about Bob's account from her group.
#[test]
fn a_group_signs_for_its_own_accounts_only() {
    let (group, other) = (Group::new(GROUP, 3), Group::new(MetaGroupId::new(1), 3));
    let mut map = group.map(3);
    let bob = AccountId::from_bytes([9; 16]);
    let team = TeamHead {
        account: bob,
        ..team_head(NOW)
    };
    let space = SpaceHead {
        account: bob,
        ..space_head(NOW)
    };
    let ends = SignedEnds {
        account: bob,
        space: space.space,
        at: NOW,
        ends: Vec::new(),
    };
    // With one group in the storage it is the one of everybody.
    let key = |map: &_| GroupKeys::of(map).certified(&group.certificate, ACCOUNT);
    let only = key(&map).unwrap();
    assert_eq!(only.signs_for(bob), Ok(()));
    assert_eq!(only.verify_team_head(&group.sign(team)), Ok(()));

    let theirs = other.map(3);
    map.groups.extend(theirs.groups);
    map.key_numbers.extend(theirs.key_numbers);
    let key = key(&map).unwrap();
    assert_eq!(key.signs_for(ACCOUNT), Ok(()));
    assert_eq!(key.verify_team_head(&group.sign(team_head(NOW))), Ok(()));
    assert_eq!(key.signs_for(bob), Err(NoGroupKey::GroupNotKnown));
    let refused = Err(VerifyError::BadKey);
    assert_eq!(key.verify_team_head(&group.sign(team)), refused);
    assert_eq!(key.verify_space_head(&group.sign(space)), refused);
    assert_eq!(key.verify_ends(&group.sign(ends)), refused);
}
