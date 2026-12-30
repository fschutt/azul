//! The signature sets of suite 3 in the team log. The signatures here are real ones, Ed25519 and ML-DSA-87
//! together, and `azlin_seams::SetVerifier` checks them as in production; every other test of the crate uses fake
//! sets. Whoever signs an entry, signs it with both: a device, a delegate, the payments service, a way back in, and
//! everybody who signs along.

use std::collections::BTreeMap;

use azlin_regbase::{CosignedBy, SignerPublic, StrongColumns, Way};
use azlin_seams::{max_sig_len, sign_set, AccountKind, ByteCount, FakeSets, SetVerifier};
use azul_crypto::policy::Policy;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::rng::testing::SeqRng;
use azul_crypto::sig::{sig_keygen, SigSet, SigningKeys};

use super::kit::{device, device_add_op, genesis_op, keys, member, passkeys_op, random, seal_key};
use super::signed::{invite_op, party, SignedKit};
use crate::account::account_number;
use crate::admit::{admit, Invalid, Refusal};
use crate::apply::apply;
use crate::devices::PublicKeys;
use crate::ops::{EntitlementState, EntitlementVersion, Op, OpName, WayKeys};
use crate::proposal::{RawEntry, Signer, TrustedKeys};
use crate::state::TeamState;
use crate::verify::verify_signatures;

/// The policy of the tests: the strongest suite, at a fixed time.
fn policy() -> Policy {
    Policy::strongest().at(1_800_000_000)
}

/// A key pair of suite 3, made from a number.
fn pair(seed: u8) -> (SigningKeys, SignerPublic) {
    let mut rng = SeqRng::counting(seed, 1 << 16);
    let (public, signing) = sig_keygen(SUITE_STRONG_1024, &mut rng).expect("keys of suite 3");
    let public = SignerPublic::new(SUITE_STRONG_1024, &public.to_bytes()).expect("a bundle");
    (signing, public)
}

/// The keys of a device that signs with this key.
fn device_keys(sign: &SignerPublic) -> PublicKeys {
    let seal = keys(1).columns().kem_pub().to_vec();
    let columns = StrongColumns::new(SUITE_STRONG_1024, seal, sign.keys().to_vec());
    PublicKeys::from_columns(columns.expect("the lengths fit")).expect("a suite that signs")
}

/// A signature set of these keys.
fn set_of(keys: &SigningKeys, preimage: &[u8]) -> Vec<u8> {
    let mut rng = SeqRng::counting(9, 1 << 16);
    sign_set(&policy(), keys, preimage, &mut rng).expect("a signature set")
}

/// The set with one of its two signatures.
fn only(set: &[u8], which: usize) -> Vec<u8> {
    let mut set = SigSet::from_bytes(set, &policy().limits).expect("a set");
    assert_eq!(set.records.len(), 2, "suite 3 has two signatures");
    set.records = vec![set.records[which].clone()];
    set.to_bytes()
}

/// A team in which all who can sign have real keys: the owner's device 1, his paper, a delegate and the payments
/// service.
struct Team {
    kit: SignedKit,
    device: SigningKeys,
    paper: SigningKeys,
    delegate: (SigningKeys, SignerPublic),
    payments: (SigningKeys, SignerPublic),
}

impl Team {
    fn new() -> Team {
        let (first, first_public) = pair(1);
        let (paper, paper_public) = pair(2);
        let mut kit = SignedKit::empty();
        kit.state = TeamState::empty(account_number(&first_public, &random()));
        let mut team = Team {
            kit,
            device: first,
            paper,
            delegate: pair(3),
            payments: pair(4),
        };
        let mut genesis = genesis_op(AccountKind::Team);
        if let Op::Genesis {
            device_keys: of, ..
        } = &mut genesis
        {
            *of = device_keys(&first_public);
        }
        let way = WayKeys {
            sign: paper_public,
            seal: seal_key(60),
        };
        let delegate = Op::Delegate {
            key: team.delegate.1.clone(),
            ops: [OpName::MemberInvite].into_iter().collect(),
            expires: None,
        };
        // All of them have the stamp of the first entry, as the first change of a new account has.
        for op in [
            genesis,
            passkeys_op(1, &[1]),
            Op::RecoverySet {
                member: member(1),
                number: azlin_seams::Epoch::FIRST,
                ways: BTreeMap::from([(Way::Code, way)]),
            },
            delegate,
        ] {
            let mut entry = team.kit.entry_by(1, &[], op);
            entry.sig = set_of(&team.device, &entry.preimage);
            team.takes(&entry);
        }
        team.kit.advance(10);
        team
    }

    fn verdict(&self, entry: &RawEntry) -> Result<(), Refusal> {
        self.check(entry).map(|_| ())
    }

    fn check(&self, entry: &RawEntry) -> Result<crate::apply::Admitted, Refusal> {
        let trusted = TrustedKeys::new(vec![self.payments.1.clone()]).with_passkeys_of(party());
        let verifier = SetVerifier::new(policy());
        let state = self.kit.settled();
        let proposal = verify_signatures(&state, entry, &verifier, &trusted, self.kit.decoder())?;
        admit(&state, &proposal, self.kit.stamp())
    }

    fn takes(&mut self, entry: &RawEntry) {
        let admitted = self
            .check(entry)
            .unwrap_or_else(|why| panic!("{:?}: {why}", entry.op));
        assert!(apply(&mut self.kit.state, admitted).applied);
    }

    /// An entry of each kind of signer, with the keys that belong to it.
    fn one_of_each(&self) -> Vec<(&'static str, RawEntry, &SigningKeys)> {
        let entitlement = Op::Entitlement {
            version: EntitlementVersion(1),
            state: EntitlementState::Active,
            quota: ByteCount::gib(100),
            seats: 5,
        };
        let by_delegate = Signer::DelegateKey(self.delegate.1.id());
        let paper = Signer::Recovery {
            member: member(1),
            way: Way::Code,
        };
        let first = Signer::Device(device(1));
        let entry = |signer, op| self.kit.entry(signer, op, &[], None);
        vec![
            ("a device", entry(first, invite_op(2, &[])), &self.device),
            (
                "a delegate",
                entry(by_delegate, invite_op(3, &[])),
                &self.delegate.0,
            ),
            (
                "the payments service",
                entry(Signer::PaymentsKey, entitlement),
                &self.payments.0,
            ),
            (
                "a way back in",
                entry(paper, device_add_op(1, 5)),
                &self.paper,
            ),
        ]
    }
}

/// Example: in ten years somebody computes the Ed25519 key of a delegate from its public half. He still cannot
/// sign an entry, because the other signature is missing.
#[test]
fn one_signature_of_the_two_is_refused_whoever_signs() {
    let team = Team::new();
    for (who, mut entry, keys) in team.one_of_each() {
        let whole = set_of(keys, &entry.preimage);
        entry.sig = whole.clone();
        assert_eq!(team.verdict(&entry), Ok(()), "{who}: both signatures");
        for (what, sig) in [
            ("the classic signature alone", only(&whole, 0)),
            ("the other signature alone", only(&whole, 1)),
            ("64 bytes, as a signature of the old kind has", vec![7; 64]),
            ("no signature", Vec::new()),
        ] {
            entry.sig = sig;
            let verdict = team.verdict(&entry);
            assert_eq!(verdict, Err(Refusal::BadSignature), "{who}: {what}");
        }
    }
}

#[test]
fn one_signature_of_the_two_is_refused_of_somebody_who_signs_along() {
    let team = Team::new();
    let mut entry = team.kit.entry_by(1, &[], invite_op(2, &[]));
    entry.sig = set_of(&team.device, &entry.preimage);
    let whole = set_of(&team.paper, &entry.preimage);
    let paper = CosignedBy::Recovery {
        member: member(1),
        way: Way::Code,
    };
    entry.cosigs = vec![(paper, whole.clone())];
    assert_eq!(team.verdict(&entry), Ok(()));
    for which in [0, 1] {
        entry.cosigs = vec![(paper, only(&whole, which))];
        assert_eq!(team.verdict(&entry), Err(Refusal::BadSignature));
    }
}

#[test]
fn a_set_of_another_key_or_of_another_entry_is_refused() {
    let team = Team::new();
    let mut entry = team.kit.entry_by(1, &[], invite_op(2, &[]));
    let another = team.kit.entry_by(1, &[], invite_op(3, &[]));
    for (what, sig) in [
        ("another key", set_of(&team.paper, &entry.preimage)),
        ("another entry", set_of(&team.device, &another.preimage)),
    ] {
        entry.sig = sig;
        assert_eq!(team.verdict(&entry), Err(Refusal::BadSignature), "{what}");
    }
}

#[test]
fn the_fake_sets_of_the_other_tests_are_no_signatures() {
    let team = Team::new();
    let entry = team.kit.entry_by(1, &[], invite_op(2, &[]));
    assert_eq!(team.verdict(&entry), Err(Refusal::BadSignature));
    let bundle = team.payments.1.keys();
    let tag = FakeSets::sign(bundle, &entry.preimage);
    assert_eq!(tag.len(), 32);
}

#[test]
fn a_signature_set_fits_an_entry() {
    let team = Team::new();
    let set = set_of(&team.device, b"some bytes");
    assert!(
        set.len() > 4_700 && set.len() <= max_sig_len(),
        "{} bytes",
        set.len()
    );
}

/// Example: a thief has Anna's phone and lets a tablet in whose key for sealing is no point of the curve. Her
/// next key would have to be sealed to it, and that fails for every device of hers.
#[test]
fn a_key_that_nothing_can_be_sealed_to_is_refused() {
    let kit = SignedKit::new(AccountKind::Team);
    let long = keys(5).columns().kem_pub().len();
    let sign = keys(5).columns().sig_pub().to_vec();
    let broken = StrongColumns::new(SUITE_STRONG_1024, vec![5; long], sign).expect("the lengths");
    let broken = PublicKeys::from_columns(broken).expect("a suite that signs");
    let refused = Err(Refusal::Invalid(Invalid::Args(
        "nothing can be sealed to one of these keys",
    )));
    let mut comes = device_add_op(1, 5);
    assert_eq!(kit.verdict(&kit.entry_by(1, &[], comes.clone())), Ok(()));
    if let Op::DeviceAdd { keys, .. } = &mut comes {
        *keys = broken.clone();
    }
    assert_eq!(kit.verdict(&kit.entry_by(1, &[], comes)), refused);
    let row = azlin_regbase::SealPublic::new(SUITE_STRONG_1024, vec![5; long]).expect("the length");
    let paper = |seal| {
        let sign = super::kit::delegate_key(60);
        Op::RecoverySet {
            member: member(1),
            number: azlin_seams::Epoch::FIRST,
            ways: BTreeMap::from([(Way::Code, WayKeys { sign, seal })]),
        }
    };
    assert_eq!(
        kit.verdict(&kit.entry_by(1, &[], paper(seal_key(60)))),
        Ok(())
    );
    assert_eq!(
        kit.verdict(&kit.entry_by(1, &[], paper(row.clone()))),
        refused
    );
    let audit = Op::AuditKeySet { audit_pub: row };
    assert_eq!(kit.verdict(&kit.entry_by(1, &[], audit)), refused);
    let next = Op::MemberRekey {
        member: member(1),
        keys: crate::ops::NextMemberKeys {
            epoch: azlin_seams::Epoch::new(2).expect("a number"),
            keys: broken,
        },
    };
    assert_eq!(kit.verdict(&kit.entry_by(1, &[], next)), refused);
}
