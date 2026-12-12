//! Reshare and rotation: the wraps stay valid or move, the old shares are retired, nothing is
//! half done, and every buffer that held a secret is wiped.

use super::*;
use crate::custody::owner_root_custody;
use crate::shares::{join_and_check, open_share, OfficerSecrets, SeedShare};
use crate::testkit::{seed_of, BrokenRng, Rig, TestRng};
use azul_crypto::registry::{SUITE_HYBRID_768, SUITE_ROOT_1024, SUITE_STRONG_1024};
use azul_crypto::seal::peek;
use azul_crypto::{CryptoError, RngError};

/// A source that gives the same byte for ever: a broken generator.
struct ConstRng(u8);

impl Rng for ConstRng {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        out.fill(self.0);
        Ok(())
    }
}

const BOB_KEY: &[u8] = b"the member key of Bob (a throw-away test value)";

fn rig(key_byte: u8) -> Rig {
    Rig::new(Custody::member(2, 3).unwrap(), key_byte, 700)
}

/// New officers for a custody, and the handover to them.
fn handover_for(custody: Custody, rng: &mut TestRng) -> (Handover, Vec<OfficerSecrets>) {
    let (bundles, secrets): (Vec<_>, Vec<_>) =
        (0..custody.n()).map(|_| OfficerSecrets::generate(&[custody.share_suite()], custody.sig_suite(), rng).unwrap()).unzip();
    (Handover::new(custody, bundles).unwrap(), secrets)
}

fn open_all(policy: &Policy, sealed: &[SealedShare], secrets: &[&OfficerSecrets]) -> Vec<SeedShare> {
    sealed.iter().zip(secrets).map(|(item, officer)| open_share(policy, item, &officer.kem).unwrap()).collect()
}

/// The shares the rig's own officers hold.
fn old_shares(rig: &Rig) -> Vec<SeedShare> {
    let secrets: Vec<&OfficerSecrets> = rig.officers.iter().map(|(_, secrets)| secrets).collect();
    open_all(&rig.policy, &rig.stored, &secrets)
}

fn two_wraps(rig: &Rig, rng: &mut TestRng) -> Vec<MemberWrap> {
    let ada = MemberWrap { member_id: rig.member_id.clone(), wrap: rig.wrap.clone() };
    let bob = MemberWrap { member_id: b"member-bob".to_vec(), wrap: wrap_member_key(&rig.policy, b"member-bob", BOB_KEY, &rig.escrow, rng).unwrap() };
    vec![ada, bob]
}

#[test]
fn a_handover_needs_n_officers_that_can_take_a_share_and_sign() {
    let mut rng = TestRng::new(701);
    let custody = Custody::member(2, 3).unwrap();
    let (good, _) = handover_for(custody, &mut rng);
    let bundles = good.officers().to_vec();
    assert_eq!(good.custody(), &custody);

    assert_eq!(Handover::new(custody, bundles[..2].to_vec()), Err(EscrowError::Custody { field: "officers", value: 2, min: 3, max: 3 }));
    let repeated = vec![bundles[0].clone(), bundles[1].clone(), bundles[0].clone()];
    assert_eq!(Handover::new(custody, repeated), Err(EscrowError::Malformed("escrow-officers-repeated")));

    let (weak_bundle, _) = OfficerSecrets::generate(&[SUITE_HYBRID_768], SUITE_STRONG_1024, &mut rng).unwrap();
    let with_weak = vec![bundles[0].clone(), bundles[1].clone(), weak_bundle];
    assert_eq!(Handover::new(custody, with_weak), Err(EscrowError::SuiteTooWeak { suite: 2, needed: 3 }));

    let (other_sig, _) = OfficerSecrets::generate(&[SUITE_STRONG_1024], SUITE_HYBRID_768, &mut rng).unwrap();
    let with_other_sig = vec![bundles[0].clone(), bundles[1].clone(), other_sig];
    assert_eq!(Handover::new(custody, with_other_sig), Err(EscrowError::Malformed("escrow-officer-sig-suite")));
}

#[test]
fn the_roster_of_a_handover_numbers_the_officers_from_1() {
    let (handover, _) = handover_for(Custody::member(2, 3).unwrap(), &mut TestRng::new(702));
    let roster = handover.roster();
    assert_eq!(roster.iter().map(|entry| entry.index).collect::<Vec<_>>(), [1, 2, 3]);
    for (entry, officer) in roster.iter().zip(handover.officers()) {
        assert_eq!(entry.keys, officer.verify);
    }
}

#[test]
fn a_handover_binds_the_custody_and_every_officer_into_what_it_absorbs() {
    let mut rng = TestRng::new(703);
    let custody = Custody::member(2, 3).unwrap();
    let (one, _) = handover_for(custody, &mut rng);
    let (two, _) = handover_for(custody, &mut rng);
    let absorbed = |handover: &Handover| {
        let mut out = Vec::new();
        handover.absorb(&mut out);
        out
    };
    assert_eq!(absorbed(&one), absorbed(&one.clone()));
    assert_ne!(absorbed(&one), absorbed(&two), "other officers");
    let mut swapped = one.officers().to_vec();
    swapped.swap(0, 1);
    assert_ne!(absorbed(&one), absorbed(&Handover::new(custody, swapped).unwrap()), "the order of the officers");
    let three_of_three = Handover::new(Custody::member(3, 3).unwrap(), one.officers().to_vec()).unwrap();
    assert_ne!(absorbed(&one), absorbed(&three_of_three), "k");
}

#[test]
fn a_reshare_keeps_the_key_and_every_wrap_and_gives_new_shares_of_the_next_generation() {
    let rig = rig(61);
    let mut rng = TestRng::new(704);
    let (handover, officers) = handover_for(Custody::member(2, 3).unwrap(), &mut rng);
    let mut wiped = WipeReport::new();
    let reshared = reshare(&rig.policy, &rig.seed, &rig.escrow, rig.generation, &handover, &mut rng, &mut wiped).unwrap();

    assert_eq!(reshared.generation, rig.generation + 1);
    assert_eq!(reshared.sealed.len(), 3);
    for (i, item) in reshared.sealed.iter().enumerate() {
        assert_eq!(item.escrow_key_id, rig.escrow.id());
        assert_eq!(item.generation, rig.generation + 1);
        assert_eq!(usize::from(item.index), i + 1);
    }
    // Any two of the new shares rebuild the same key, and the old wrap still opens.
    let secrets: Vec<&OfficerSecrets> = officers.iter().collect();
    let shares = open_all(&rig.policy, &reshared.sealed, &secrets);
    for (a, b) in [(0, 1), (0, 2), (1, 2)] {
        let (seed, secret) = join_and_check(&[shares[a].duplicate(), shares[b].duplicate()], &rig.escrow).unwrap();
        assert_eq!(seed, rig.seed);
        let plain = open_wrap(&rig.policy, &secret, &rig.escrow.id(), &rig.member_id, &rig.wrap).unwrap();
        assert_eq!(plain.as_slice(), rig.member_key.as_slice(), "shares {a} and {b}");
    }
    // The polynomial is fresh: the new shares are not the old ones.
    let old = old_shares(&rig);
    for (new, before) in shares.iter().zip(&old) {
        assert_ne!(new, before);
    }
    // The fresh shares and the check key were wiped.
    assert!(wiped.all_zeroed());
    assert_eq!(wiped.count("share"), 3);
    assert_eq!(wiped.count("escrow-secret"), 1);
}

#[test]
fn the_old_shares_are_retired_by_the_generation_and_do_not_mix_with_the_new_ones() {
    let rig = rig(62);
    let mut rng = TestRng::new(705);
    let (handover, officers) = handover_for(Custody::member(2, 3).unwrap(), &mut rng);
    let reshared = reshare(&rig.policy, &rig.seed, &rig.escrow, rig.generation, &handover, &mut rng, &mut WipeReport::new()).unwrap();
    let secrets: Vec<&OfficerSecrets> = officers.iter().collect();
    let new = open_all(&rig.policy, &reshared.sealed, &secrets);
    let old = old_shares(&rig);

    // One old share and one new share are two points of two different polynomials.
    assert_eq!(join_and_check(&[old[0].duplicate(), new[1].duplicate()], &rig.escrow).err(), Some(EscrowError::SeedMismatch));
    assert_eq!(join_and_check(&[new[0].duplicate(), old[1].duplicate()], &rig.escrow).err(), Some(EscrowError::SeedMismatch));

    // A sealed share of one generation does not open under the label of the other.
    let mut relabelled_old = rig.stored[0].clone();
    relabelled_old.generation = reshared.generation;
    assert!(open_share(&rig.policy, &relabelled_old, &rig.officers[0].1.kem).is_err());
    let mut relabelled_new = reshared.sealed[0].clone();
    relabelled_new.generation = rig.generation;
    assert!(open_share(&rig.policy, &relabelled_new, &officers[0].kem).is_err());
}

#[test]
fn the_honest_limit_k_old_shares_still_give_the_seed_so_leaked_shares_need_a_rotation() {
    let rig = rig(63);
    let mut rng = TestRng::new(706);
    let (handover, _) = handover_for(Custody::member(2, 3).unwrap(), &mut rng);
    reshare(&rig.policy, &rig.seed, &rig.escrow, rig.generation, &handover, &mut rng, &mut WipeReport::new()).unwrap();
    let old = old_shares(&rig);
    let (seed, _) = join_and_check(&[old[0].duplicate(), old[2].duplicate()], &rig.escrow).unwrap();
    assert_eq!(seed, rig.seed, "a reshare does not change the seed");
}

#[test]
fn a_reshare_may_change_k_and_n() {
    let rig = rig(64);
    let mut rng = TestRng::new(707);
    let (handover, officers) = handover_for(Custody::member(3, 5).unwrap(), &mut rng);
    let reshared = reshare(&rig.policy, &rig.seed, &rig.escrow, rig.generation, &handover, &mut rng, &mut WipeReport::new()).unwrap();
    assert_eq!(reshared.sealed.len(), 5);
    let secrets: Vec<&OfficerSecrets> = officers.iter().collect();
    let shares = open_all(&rig.policy, &reshared.sealed, &secrets);
    let three: Vec<SeedShare> = [0, 2, 4].iter().map(|i| shares[*i].duplicate()).collect();
    assert_eq!(join_and_check(&three, &rig.escrow).unwrap().0, rig.seed);
    let two: Vec<SeedShare> = [0, 2].iter().map(|i| shares[*i].duplicate()).collect();
    assert_eq!(join_and_check(&two, &rig.escrow).err(), Some(EscrowError::SeedMismatch));
}

#[test]
fn a_reshare_of_the_owners_root_stays_two_of_three_with_suite_4_seals() {
    let rig = Rig::new(owner_root_custody(), 65, 708);
    let mut rng = TestRng::new(709);
    let (handover, _) = handover_for(owner_root_custody(), &mut rng);
    assert_eq!((handover.custody().k(), handover.custody().n()), (2, 3));
    let reshared = reshare(&rig.policy, &rig.seed, &rig.escrow, rig.generation, &handover, &mut rng, &mut WipeReport::new()).unwrap();
    assert_eq!(reshared.sealed.len(), 3);
    for item in &reshared.sealed {
        assert_eq!(peek(&item.envelope).unwrap().suite, SUITE_ROOT_1024);
    }
}

#[test]
fn a_reshare_refuses_a_seed_of_another_key_a_failing_source_and_the_end_of_the_counter() {
    let rig = rig(66);
    let mut rng = TestRng::new(710);
    let (handover, _) = handover_for(Custody::member(2, 3).unwrap(), &mut rng);
    let mut wiped = WipeReport::new();
    let foreign = seed_of(99);
    assert_eq!(reshare(&rig.policy, &foreign, &rig.escrow, rig.generation, &handover, &mut rng, &mut wiped).err(), Some(EscrowError::SeedMismatch));
    assert!(wiped.all_zeroed(), "the check key was wiped");
    assert_eq!(
        reshare(&rig.policy, &rig.seed, &rig.escrow, u32::MAX, &handover, &mut rng, &mut WipeReport::new()).err(),
        Some(EscrowError::Malformed("escrow-generation"))
    );
    let error = reshare(&rig.policy, &rig.seed, &rig.escrow, rig.generation, &handover, &mut BrokenRng, &mut WipeReport::new()).unwrap_err();
    assert_eq!(error.crypto(), Some(&CryptoError::Rng));
}

#[test]
fn a_rotation_moves_every_wrap_to_a_new_key_and_retires_the_old_one() {
    let rig = rig(67);
    let mut rng = TestRng::new(711);
    let wraps = two_wraps(&rig, &mut rng);
    let (_, old_secret) = derive_escrow_key(&rig.seed).unwrap();
    let (handover, officers) = handover_for(Custody::member(2, 3).unwrap(), &mut rng);
    let mut wiped = WipeReport::new();
    let old = RetiringKey { escrow: &rig.escrow, secret: &old_secret };
    let rotated = rotate(&rig.policy, &old, &wraps, &handover, &mut rng, &mut wiped).unwrap();

    assert_ne!(rotated.escrow.id(), rig.escrow.id());
    assert_eq!(rotated.generation, INITIAL_GENERATION);
    assert_eq!(rotated.sealed.len(), 3);
    for item in &rotated.sealed {
        assert_eq!(item.escrow_key_id, rotated.escrow.id());
        assert_eq!(item.generation, INITIAL_GENERATION);
    }
    assert_eq!(rotated.wraps.iter().map(|item| item.member_id.clone()).collect::<Vec<_>>(), [b"member-ada".to_vec(), b"member-bob".to_vec()]);

    // The new shares rebuild the new key, and the new key opens every new wrap.
    let secrets: Vec<&OfficerSecrets> = officers.iter().collect();
    let shares = open_all(&rig.policy, &rotated.sealed, &secrets);
    let (_, new_secret) = join_and_check(&[shares[0].duplicate(), shares[2].duplicate()], &rotated.escrow).unwrap();
    let keys = [rig.member_key.as_slice(), BOB_KEY];
    for (item, key) in rotated.wraps.iter().zip(keys) {
        assert_eq!(peek(&item.wrap).unwrap().suite, SUITE_ROOT_1024);
        assert_eq!(peek(&item.wrap).unwrap().key_id, rotated.escrow.id());
        let plain = open_wrap(&rig.policy, &new_secret, &rotated.escrow.id(), &item.member_id, &item.wrap).unwrap();
        assert_eq!(plain.as_slice(), key);
    }

    // The old key opens none of them, the old wraps are not the new ones, and old shares do not mix.
    for (item, before) in rotated.wraps.iter().zip(&wraps) {
        assert_ne!(item.wrap, before.wrap);
        assert_eq!(open_wrap(&rig.policy, &old_secret, &rig.escrow.id(), &item.member_id, &item.wrap).err(), Some(EscrowError::WrongEscrowKey));
    }
    let before = old_shares(&rig);
    assert_eq!(join_and_check(&[before[0].duplicate(), before[1].duplicate()], &rotated.escrow).err(), Some(EscrowError::SeedMismatch));
    assert_eq!(join_and_check(&[before[0].duplicate(), shares[1].duplicate()], &rotated.escrow).err(), Some(EscrowError::SeedMismatch));

    // Every buffer that held the new seed, a new share or a member key was wiped.
    assert!(wiped.all_zeroed());
    assert_eq!(wiped.count("new-seed"), 1);
    assert_eq!(wiped.count("escrow-secret"), 1);
    assert_eq!(wiped.count("share"), 3);
    assert_eq!(wiped.count("member-key"), 2);
}

#[test]
fn a_rotation_with_no_wraps_still_makes_a_new_key() {
    let rig = rig(68);
    let mut rng = TestRng::new(712);
    let (_, old_secret) = derive_escrow_key(&rig.seed).unwrap();
    let (handover, _) = handover_for(Custody::member(2, 3).unwrap(), &mut rng);
    let old = RetiringKey { escrow: &rig.escrow, secret: &old_secret };
    let rotated = rotate(&rig.policy, &old, &[], &handover, &mut rng, &mut WipeReport::new()).unwrap();
    assert!(rotated.wraps.is_empty());
    assert_ne!(rotated.escrow.id(), rig.escrow.id());
}

#[test]
fn a_rotation_is_all_or_nothing_and_still_wipes() {
    let rig = rig(69);
    let mut rng = TestRng::new(713);
    let (_, old_secret) = derive_escrow_key(&rig.seed).unwrap();
    let (handover, _) = handover_for(Custody::member(2, 3).unwrap(), &mut rng);
    let old = RetiringKey { escrow: &rig.escrow, secret: &old_secret };

    // The second wrap is damaged: the first one was opened and re-sealed, and nothing comes out.
    let mut wraps = two_wraps(&rig, &mut rng);
    let last = wraps[1].wrap.len() - 1;
    wraps[1].wrap[last] ^= 1;
    let mut wiped = WipeReport::new();
    assert_eq!(rotate(&rig.policy, &old, &wraps, &handover, &mut rng, &mut wiped).err(), Some(EscrowError::WrapDoesNotOpen));
    assert!(wiped.all_zeroed());
    assert_eq!(wiped.count("new-seed"), 1);
    assert_eq!(wiped.count("member-key"), 1, "the member key that was opened is wiped");

    // A wrap of another escrow key.
    let other = Rig::new(Custody::member(2, 3).unwrap(), 70, 714);
    let foreign = vec![MemberWrap { member_id: other.member_id.clone(), wrap: other.wrap.clone() }];
    assert_eq!(rotate(&rig.policy, &old, &foreign, &handover, &mut rng, &mut WipeReport::new()).err(), Some(EscrowError::WrongEscrowKey));
}

#[test]
fn a_rotation_is_capped_and_refuses_a_failing_or_repeating_random_source() {
    let rig = rig(9);
    let mut rng = TestRng::new(715);
    let (_, old_secret) = derive_escrow_key(&rig.seed).unwrap();
    let (handover, _) = handover_for(Custody::member(2, 3).unwrap(), &mut rng);
    let old = RetiringKey { escrow: &rig.escrow, secret: &old_secret };

    let many: Vec<MemberWrap> = (0..=MAX_ROTATION_WRAPS).map(|_| MemberWrap { member_id: Vec::new(), wrap: Vec::new() }).collect();
    let error = rotate(&rig.policy, &old, &many, &handover, &mut rng, &mut WipeReport::new()).unwrap_err();
    assert_eq!(error.crypto(), Some(&CryptoError::TooLarge { what: "escrow-rotation-wraps", len: MAX_ROTATION_WRAPS + 1, max: MAX_ROTATION_WRAPS }));

    let error = rotate(&rig.policy, &old, &[], &handover, &mut BrokenRng, &mut WipeReport::new()).unwrap_err();
    assert_eq!(error.crypto(), Some(&CryptoError::Rng));

    // The old seed is 64 bytes of 9. A source that gives 9 for ever makes the same key again.
    let mut wiped = WipeReport::new();
    assert_eq!(rotate(&rig.policy, &old, &[], &handover, &mut ConstRng(9), &mut wiped).err(), Some(EscrowError::Malformed("escrow-rotation-same-key")));
    assert!(wiped.all_zeroed());
    assert_eq!(wiped.count("new-seed"), 1);
}
