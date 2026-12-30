use std::sync::Arc;

use azlin_chain::{
    AskedTime, Document, DocumentRefusal, GroupTime, LastEntry, NotByTheGroup, Running, Signed,
    SignedEnds, SpaceHead, SpaceLog, TeamHead, TimeQuestion, TimeQuestions,
};
use azlin_cluster_map::{
    fixture,
    keys::PublicKeys,
    map::{self, ClusterMap, GroupNumbers, KeyNumbers, Rule},
};
use azlin_creds::{certify, CertError, Certificate, SeedSigner, Signer};
use azlin_merkle::LeafIndex;
use azlin_regbase::{AccountId, DocumentKey, KeyEpoch, MetaGroupId, Place};
use azlin_seams::{
    hash48, ChainSeq, Entropy, EntropyError, Hash48, RestoreEpoch, SpaceId, Span, Stamp,
    VerifyError,
};
use azlin_wire::values::CertificateBytes;
use azul_crypto::{rng::OsRng, Rng};

use super::{GroupKey, GroupKeys, Home, NoGroupKey};

pub(crate) const NOW: Stamp = Stamp::from_secs(1_830_000_000);
pub(crate) const GROUP: MetaGroupId = MetaGroupId::new(0);
/// The account of this device.
pub(crate) const ACCOUNT: AccountId = AccountId::from_bytes([1; 16]);

pub(crate) struct Random;

impl Entropy for Random {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        OsRng.fill(out).map_err(|_| EntropyError::Os)
    }
}

/// The identity key of the group and the key that signs, with the certificate of the first for the second.
pub(crate) struct Group {
    identity: Arc<SeedSigner>,
    signs: DocumentKey,
    certificate: Certificate,
}

impl Group {
    pub(crate) fn new(group: MetaGroupId, number: u32) -> Group {
        let identity = SeedSigner::generate(&mut Random).unwrap();
        Group::with(Arc::new(identity), group, number)
    }

    /// The same group after a change of the key that signs.
    fn new_key(before: &Group, number: u32) -> Group {
        let identity = Arc::clone(&before.identity);
        Group::with(identity, before.certificate.group, number)
    }

    fn with(identity: Arc<SeedSigner>, group: MetaGroupId, number: u32) -> Group {
        let signs = DocumentKey::generate(&mut Random).unwrap();
        let certificate = certify(
            &*identity,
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
        map.groups.push(map::GroupKey {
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

    /// The certificate as it stands in a proof.
    pub(crate) fn certificate(&self) -> CertificateBytes {
        CertificateBytes::new(self.certificate.encode().unwrap()).unwrap()
    }

    /// The key of this group, as a device with the right map knows it.
    pub(crate) fn key(&self) -> GroupKey {
        let number = self.certificate.epoch.get();
        GroupKeys::of(&self.map(number))
            .certified(&self.certificate, ACCOUNT)
            .unwrap()
    }

    /// What this group says to a device that asked for the time at `at`.
    pub(crate) fn says_time(&self, time: Stamp, at: Running) -> GroupTime {
        let question = TimeQuestion::from_bytes([7; TimeQuestion::LEN]);
        let questions = TimeQuestions::new([&question]).unwrap();
        let signed = self.sign(questions.time(self.certificate.group, time));
        let answer = questions.answer(LeafIndex(0), &signed).unwrap();
        let asked = AskedTime::new(question, at);
        let checked = self
            .key()
            .checks(|by| answer.check(&asked, self.certificate.group, None, by));
        checked.unwrap()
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

fn checks_team(key: &GroupKey, head: &Signed<TeamHead>) -> Result<(), DocumentRefusal> {
    let account = head.told().account;
    key.checks(|by| head.check(account, by).map(|_| ()))
}

fn checks_space(key: &GroupKey, head: &Signed<SpaceHead>) -> Result<(), DocumentRefusal> {
    let (account, space) = (head.told().account, head.told().space);
    key.checks(|by| head.check(account, space, by).map(|_| ()))
}

const fn bad(why: VerifyError) -> Result<(), DocumentRefusal> {
    Err(DocumentRefusal::NotSigned(NotByTheGroup::BadSignature(why)))
}

const NOT_KNOWN: Result<(), DocumentRefusal> =
    Err(DocumentRefusal::NotSigned(NotByTheGroup::KeyNotKnown));

pub(crate) fn team_head(signed: Stamp) -> TeamHead {
    TeamHead {
        account: ACCOUNT,
        place: place(7),
        state: hash("state"),
        times: hash("times"),
        signed,
    }
}

pub(crate) fn space_head(signed: Stamp) -> SpaceHead {
    SpaceHead {
        account: ACCOUNT,
        space: SpaceId::from_bytes([2; 16]),
        place: place(3),
        times: hash("times"),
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
    assert_eq!(checks_team(&key, &group.sign(team_head(NOW))), Ok(()));
    assert_eq!(checks_space(&key, &group.sign(space_head(NOW))), Ok(()));
}

/// Each document that a server changes, takes from another group or signs itself.
#[test]
fn nobody_else_signs_for_the_group() {
    let group = Group::new(GROUP, 3);
    let key = group.key();

    // Said again with another content.
    let head = group.sign(team_head(NOW));
    let wrong = bad(VerifyError::BadSignature);
    let other = TeamHead {
        place: place(6),
        ..team_head(NOW)
    };
    assert_eq!(checks_team(&key, &changed(&head, other)), wrong);
    // Another key, under its own name and under the name of ours.
    let stranger = Group::new(GROUP, 3);
    let forged = stranger.sign(team_head(NOW));
    assert_eq!(checks_team(&key, &forged), NOT_KNOWN);
    let signer = group.signs.public().id();
    let signatures = forged.signatures().to_vec();
    let forged = Signed::new(team_head(NOW), signer, signatures).unwrap();
    assert_eq!(checks_team(&key, &forged), wrong);
    // A key that was stolen after its time.
    let ended = bad(VerifyError::BadKey);
    let late = NOW.checked_add(Span::days(20)).unwrap();
    assert_eq!(checks_team(&key, &group.sign(team_head(late))), ended);
    let early = NOW.checked_sub(Span::days(11)).unwrap();
    assert_eq!(checks_space(&key, &group.sign(space_head(early))), ended);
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

/// Anna's laptop was off while the key of her group changed, and Carl has taken it out. The proof brings the certificate of the new key. A key for which
/// nobody vouches counts no more than before, and in a storage with two groups neither does the one of the other group.
#[test]
fn a_proof_brings_the_certificate_of_the_next_key() {
    let (group, other) = (Group::new(GROUP, 3), Group::new(MetaGroupId::new(1), 3));
    let next = Group::new_key(&group, 4);
    let home = Home {
        account: ACCOUNT,
        group: GROUP,
    };
    let bob = AccountId::from_bytes([9; 16]);
    let mut map = group.map(3);
    let one = GroupKeys::of(&map);
    let key = one.of_a_proof(&next.certificate, home, ACCOUNT).unwrap();
    assert_eq!(checks_team(&key, &next.sign(team_head(NOW))), Ok(()));
    assert!(one.of_a_proof(&next.certificate, home, bob).is_ok());
    let of = |keys: &GroupKeys, group: &Group, account| {
        let key = keys.of_a_proof(&group.certificate, home, account);
        key.map(|_| ()).unwrap_err()
    };
    let unknown = NoGroupKey::NotCertified(CertError::UnknownIdentity);
    assert_eq!(of(&one, &Group::new(GROUP, 4), ACCOUNT), unknown);

    let theirs = other.map(3);
    map.groups.extend(theirs.groups);
    map.key_numbers.extend(theirs.key_numbers);
    let two = GroupKeys::of(&map);
    assert!(two.of_a_proof(&next.certificate, home, ACCOUNT).is_ok());
    assert_eq!(of(&two, &other, ACCOUNT), NoGroupKey::GroupNotKnown);
    assert_eq!(of(&two, &next, bob), NoGroupKey::GroupNotKnown);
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
    assert_eq!(checks_team(&only, &group.sign(team)), Ok(()));

    let theirs = other.map(3);
    map.groups.extend(theirs.groups);
    map.key_numbers.extend(theirs.key_numbers);
    let key = key(&map).unwrap();
    assert_eq!(key.signs_for(ACCOUNT), Ok(()));
    assert_eq!(checks_team(&key, &group.sign(team_head(NOW))), Ok(()));
    assert_eq!(key.signs_for(bob), Err(NoGroupKey::GroupNotKnown));
    assert_eq!(checks_team(&key, &group.sign(team)), NOT_KNOWN);
    assert_eq!(checks_space(&key, &group.sign(space)), NOT_KNOWN);
    let of = ends.space;
    let ends = group.sign(ends);
    let ends = key.checks(|by| ends.check(bob, of, by).map(|_| ()));
    assert_eq!(ends, NOT_KNOWN);
}
