//! The strong lane: keys from the old seeds, the envelope of suite 3, the signature set, the
//! refusals, the sizes, and the upgrade of an old envelope. The keys are made from fixed seeds and
//! are throw-away test keys.

use super::*;
use crate::derive::CONTEXTS;
use crate::envelope::Recipient;
use crate::ids::{Epoch, MemberId, SpaceId};
use crate::member::wrap_member_key_to_device;
use crate::seam::{FailingEntropy, SeededEntropy};
use crate::sign::MapDirectory;
use crate::space::DedupChoice;
use azul_crypto::kem::kem_keygen_from_seed;
use azul_crypto::policy::PeerRule;
use azul_crypto::registry::SUITE_HYBRID_768;

/// A fixed time for the peer rules: 2027-01-15.
const NOW: u64 = 1_800_000_000;

fn member() -> MemberId {
    MemberId::from_bytes([7u8; 16])
}

fn ctx() -> Ctx {
    Ctx::member_key(&member())
}

struct Party {
    bundle: KeyBundle,
    keys: StrongKeys,
    device: DeviceId,
}

fn party(seed: u64, device: u8) -> Party {
    let bundle = KeyBundle::generate(&mut SeededEntropy::from_u64(seed)).expect("a bundle");
    let keys = StrongKeys::from_bundle(&bundle).expect("strong keys");
    Party { bundle, keys, device: DeviceId::from_bytes([device; 16]) }
}

fn directory(parties: &[&Party]) -> MapStrongDirectory {
    let mut dir = MapStrongDirectory::new();
    for party in parties {
        dir.insert_active(party.device, party.keys.public().expect("public keys").verify);
    }
    dir
}

fn seal_to_party(from: &Party, to: &Party, plaintext: &[u8]) -> StrongEnvelope {
    let public = to.keys.public().expect("public keys");
    let context = ctx();
    wrap(
        &Policy::strongest(),
        &Target { to: &public.kem, ctx: &context },
        plaintext,
        &Signer { device: &from.device, keys: &from.keys },
        &mut SeededEntropy::from_u64(99),
    )
    .expect("a wrap")
}

/// What a refused open says: the error, or a panic when it opened.
fn refusal(outcome: Result<Zeroizing<Vec<u8>>, StrongError>) -> StrongError {
    match outcome {
        Err(error) => error,
        Ok(_) => panic!("the envelope opened, but it should not have"),
    }
}

fn flip(bytes: &mut [u8], at: usize) {
    if let Some(byte) = bytes.get_mut(at) {
        *byte ^= 1;
    }
}

#[test]
fn the_strong_keys_are_the_same_on_every_run_and_keep_the_classic_ed25519_key() {
    let a = party(1, 1);
    let again = party(1, 1);
    assert_eq!(a.keys.public().expect("public"), again.keys.public().expect("public"));
    let other = party(2, 2);
    assert_ne!(a.keys.public().expect("public").kem, other.keys.public().expect("public").kem);

    // The Ed25519 half of the strong signer IS the classic key: the directory already holds it.
    let public = a.keys.public().expect("public");
    assert_eq!(public.verify.parts.len(), 2);
    let first = public.verify.parts.first().expect("a first part");
    assert_eq!(first.public.as_slice(), a.bundle.public().sign_pub.as_slice());
}

#[test]
fn the_public_bytes_have_the_size_of_the_suite_and_read_back() {
    let a = party(1, 1);
    let public = a.keys.public().expect("public");
    let bytes = public.to_bytes();
    // The suite, the P-384 key (97) with the ML-KEM-1024 key (1,568), Ed25519 (32) with ML-DSA-87 (2,592).
    assert_eq!(bytes.len(), 2 + 97 + 1568 + 32 + 2592);
    assert_eq!(bytes.len(), 4291);
    assert_eq!(StrongPublic::from_bytes(&bytes).expect("reads back"), public);

    let short = bytes.get(..bytes.len() - 1).expect("a shorter slice");
    assert!(StrongPublic::from_bytes(short).is_err());
    let mut long = bytes.clone();
    long.push(0);
    assert!(StrongPublic::from_bytes(&long).is_err());
    let mut other_suite = bytes.clone();
    flip(&mut other_suite, 1);
    assert!(matches!(
        StrongPublic::from_bytes(&other_suite),
        Err(StrongError::Crypto(CryptoError::UnknownSuite(_)))
    ));
    // A P-384 key whose first byte is not a SEC1 tag is no key.
    let mut not_a_point = bytes.clone();
    if let Some(byte) = not_a_point.get_mut(2) {
        *byte = 0x05;
    }
    assert!(StrongPublic::from_bytes(&not_a_point).is_err());
}

#[test]
fn a_wrap_opens_with_the_recipient_and_the_sizes_are_the_ones_written_down() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let plaintext = [0x5au8; 32];
    let envelope = seal_to_party(&sender, &recipient, &plaintext);

    // The sealed body: header 24, P-384 key 97, ML-KEM-1024 ciphertext 1,568, nonce 24, length 4, body 32 + tag 16.
    assert_eq!(envelope.sealed_len(), 24 + 97 + 1568 + 24 + 4 + 32 + 16);
    assert_eq!(envelope.sealed_len(), 1765);
    // The set: header 24, count 2, Ed25519 record (2 + 2 + 16 + 4 + 64), ML-DSA-87 record (2 + 2 + 16 + 4 + 4,627).
    assert_eq!(envelope.signatures().to_bytes().len(), 4765);
    let bytes = envelope.to_bytes();
    assert_eq!(bytes.len(), 4 + 1 + 16 + 2 + ctx().as_str().len() + 4 + 1765 + 4 + 4765);

    let header = envelope.header().expect("a header");
    assert_eq!(header.suite, STRONG_SUITE);
    assert_eq!(envelope.rcpt().expect("a key id"), recipient.keys.public().expect("public").kem.key_id());
    assert_eq!(envelope.signer(), &sender.device);
    assert_eq!(envelope.ctx(), &ctx());

    let dir = directory(&[&sender]);
    let opened = open(&Policy::strongest(), &envelope, &recipient.keys, &ctx(), &dir, VerifyAt::Now).expect("opens");
    assert_eq!(opened.as_slice(), plaintext.as_slice());
}

#[test]
fn the_encoding_reads_back_and_still_opens() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let envelope = seal_to_party(&sender, &recipient, b"a key");
    let policy = Policy::strongest();
    let decoded = StrongEnvelope::from_bytes(&policy, &envelope.to_bytes()).expect("decodes");
    assert_eq!(decoded, envelope);
    let dir = directory(&[&sender]);
    let opened = open(&policy, &decoded, &recipient.keys, &ctx(), &dir, VerifyAt::Now).expect("opens");
    assert_eq!(opened.as_slice(), b"a key".as_slice());
}

#[test]
fn every_cut_of_the_encoding_is_an_error_and_never_a_panic() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let bytes = seal_to_party(&sender, &recipient, b"a key").to_bytes();
    let policy = Policy::strongest();
    for len in 0..bytes.len() {
        let cut = bytes.get(..len).expect("a cut");
        assert!(StrongEnvelope::from_bytes(&policy, cut).is_err(), "a cut at {len} is an error");
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert_eq!(StrongEnvelope::from_bytes(&policy, &trailing), Err(StrongError::Malformed("strong-trailing")));
    let mut magic = bytes.clone();
    flip(&mut magic, 0);
    assert_eq!(StrongEnvelope::from_bytes(&policy, &magic), Err(StrongError::Malformed("strong-magic")));
    let mut version = bytes.clone();
    flip(&mut version, 4);
    assert_eq!(StrongEnvelope::from_bytes(&policy, &version), Err(StrongError::Malformed("strong-version")));
}

#[test]
fn a_hostile_length_is_refused_before_anything_is_allocated() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let mut bytes = seal_to_party(&sender, &recipient, b"a key").to_bytes();
    // The length of the sealed body sits after magic 4, version 1, signer 16, ctx length 2 and the context.
    let at = 4 + 1 + 16 + 2 + ctx().as_str().len();
    for (offset, byte) in [0xffu8; 4].iter().enumerate() {
        if let Some(slot) = bytes.get_mut(at + offset) {
            *slot = *byte;
        }
    }
    assert_eq!(StrongEnvelope::from_bytes(&Policy::strongest(), &bytes), Err(StrongError::Malformed("strong-sealed")));
}

#[test]
fn the_cap_of_the_policy_is_an_error_that_says_which_input() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let bytes = seal_to_party(&sender, &recipient, b"a key").to_bytes();
    let mut policy = Policy::strongest();
    policy.limits.max_envelope = 1000;
    assert!(matches!(
        StrongEnvelope::from_bytes(&policy, &bytes),
        Err(StrongError::Crypto(CryptoError::TooLarge { what: "envelope", .. }))
    ));
}

#[test]
fn the_context_is_checked_before_the_directory_and_before_any_decryption() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let envelope = seal_to_party(&sender, &recipient, b"a key");
    let other = Ctx::member_key(&MemberId::from_bytes([8u8; 16]));
    // An empty directory would answer Unknown: the context check comes first.
    let empty = MapStrongDirectory::new();
    assert_eq!(
        refusal(open(&Policy::strongest(), &envelope, &recipient.keys, &other, &empty, VerifyAt::Now)),
        StrongError::CtxMismatch
    );
}

#[test]
fn another_recipient_does_not_open() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let stranger = party(3, 3);
    let envelope = seal_to_party(&sender, &recipient, b"a key");
    let dir = directory(&[&sender]);
    assert_eq!(
        refusal(open(&Policy::strongest(), &envelope, &stranger.keys, &ctx(), &dir, VerifyAt::Now)),
        StrongError::Crypto(CryptoError::WrongKey)
    );
}

#[test]
fn an_altered_body_fails_the_signature_before_it_is_decrypted() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let mut envelope = seal_to_party(&sender, &recipient, b"a key");
    let last = envelope.sealed.len() - 1;
    flip(&mut envelope.sealed, last);
    let dir = directory(&[&sender]);
    assert_eq!(
        refusal(open(&Policy::strongest(), &envelope, &recipient.keys, &ctx(), &dir, VerifyAt::Now)),
        StrongError::Unverified(Reason::BadSignature)
    );
}

#[test]
fn each_half_of_the_signature_set_is_needed() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let dir = directory(&[&sender]);
    for index in 0..2 {
        let mut envelope = seal_to_party(&sender, &recipient, b"a key");
        let record = envelope.sigs.records.get_mut(index).expect("a record");
        flip(&mut record.bytes, 3);
        assert_eq!(
            refusal(open(&Policy::strongest(), &envelope, &recipient.keys, &ctx(), &dir, VerifyAt::Now)),
            StrongError::Unverified(Reason::BadSignature),
            "record {index}"
        );
    }
    // A set with the post-quantum record taken away is no set of suite 3.
    let mut envelope = seal_to_party(&sender, &recipient, b"a key");
    envelope.sigs.records.truncate(1);
    assert_eq!(
        refusal(open(&Policy::strongest(), &envelope, &recipient.keys, &ctx(), &dir, VerifyAt::Now)),
        StrongError::Unverified(Reason::MissingComponent)
    );
}

#[test]
fn another_signer_is_no_signer_of_this_envelope() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let other = party(4, 4);
    let dir = directory(&[&sender, &other]);
    let mut envelope = seal_to_party(&sender, &recipient, b"a key");
    // The envelope says the other device signed: the signature is not over that signer, and the
    // other device's keys do not know the key ids of the records.
    envelope.signer = other.device;
    let outcome = open(&Policy::strongest(), &envelope, &recipient.keys, &ctx(), &dir, VerifyAt::Now);
    assert!(matches!(outcome, Err(StrongError::Unverified(_))), "{outcome:?}");
}

#[test]
fn an_unknown_a_revoked_and_an_unreachable_signer_are_refused_with_their_own_error() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let envelope = seal_to_party(&sender, &recipient, b"a key");
    let policy = Policy::strongest();

    let empty = MapStrongDirectory::new();
    assert_eq!(
        refusal(open(&policy, &envelope, &recipient.keys, &ctx(), &empty, VerifyAt::Now)),
        StrongError::Directory(DirectoryError::Unknown)
    );
    let mut revoked = directory(&[&sender]);
    revoked.revoke(&sender.device);
    assert_eq!(
        refusal(open(&policy, &envelope, &recipient.keys, &ctx(), &revoked, VerifyAt::Now)),
        StrongError::Directory(DirectoryError::Revoked)
    );
    let mut down = directory(&[&sender]);
    down.set_unavailable(true);
    assert_eq!(
        refusal(open(&policy, &envelope, &recipient.keys, &ctx(), &down, VerifyAt::Now)),
        StrongError::Directory(DirectoryError::Unavailable)
    );
}

#[test]
fn an_unknown_suite_is_an_error_even_when_the_signer_signed_it() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let mut envelope = seal_to_party(&sender, &recipient, b"a key");
    // Rewrite the header of the sealed body to a suite no build knows, and sign the result properly.
    let header = envelope.header().expect("a header");
    let unknown = AzxHeader::new(header.kind, header.fmt_ver, SuiteId(0x7777), header.key_id).to_bytes();
    for (slot, byte) in envelope.sealed.iter_mut().zip(unknown.iter()) {
        *slot = *byte;
    }
    let message = signed_message(&envelope.signer, &envelope.ctx, &envelope.sealed);
    let mut ent = SeededEntropy::from_u64(5);
    let mut rng = EntropyRng::new(&mut ent);
    envelope.sigs = sig::sign(&Policy::strongest(), &sender.keys.sign, STRONG_ENVELOPE_DOMAIN, &message, &mut rng).expect("signs");

    let dir = directory(&[&sender]);
    assert_eq!(
        refusal(open(&Policy::strongest(), &envelope, &recipient.keys, &ctx(), &dir, VerifyAt::Now)),
        StrongError::Crypto(CryptoError::UnknownSuite(0x7777))
    );
}

#[test]
fn a_weaker_recipient_needs_a_named_peer_with_an_active_rule() {
    let sender = party(1, 1);
    let (weak_public, weak_secret) = kem_keygen_from_seed(SUITE_HYBRID_768, &[5u8; 32]).expect("a suite 2 key pair");
    let context = ctx();
    let target = Target { to: &weak_public, ctx: &context };
    let signer = Signer { device: &sender.device, keys: &sender.keys };

    // The default policy writes suite 3 only.
    let refused = wrap(&Policy::strongest().at(NOW), &target, b"a key", &signer, &mut SeededEntropy::from_u64(1));
    assert!(matches!(refused, Err(StrongError::Crypto(CryptoError::Refused(_)))), "{refused:?}");

    // A rule of one peer, with a reason, allows it, and the record to log comes back.
    let rule = PeerRule::new("old-phone", &[SUITE_HYBRID_768], &[], "the phone has no strong key yet", "the owner", NOW).expect("a rule");
    let policy = Policy::strongest().at(NOW).with_peer_rule(rule);
    let (envelope, weaker_by) =
        wrap_for_peer(&policy, "old-phone", &target, b"a key", &signer, &mut SeededEntropy::from_u64(1)).expect("a wrap for the peer");
    assert!(weaker_by.is_some(), "the use of the rule is returned to be logged");
    assert_eq!(envelope.header().expect("a header").suite, SUITE_HYBRID_768);
    // Another peer does not get it.
    let other = wrap_for_peer(&policy, "another-phone", &target, b"a key", &signer, &mut SeededEntropy::from_u64(1));
    assert!(matches!(other, Err(StrongError::Crypto(CryptoError::Refused(_)))));
    // After the 90 days the rule is gone.
    let later = policy.clone().at(NOW + 91 * 24 * 60 * 60);
    let expired = wrap_for_peer(&later, "old-phone", &target, b"a key", &signer, &mut SeededEntropy::from_u64(1));
    assert!(matches!(expired, Err(StrongError::Crypto(CryptoError::Refused(_)))));

    // The reader accepts suite 2 only when its policy says so. The signature is the strong one.
    let recipient = StrongKeys { kem: weak_secret, sign: party(2, 2).keys.sign };
    let dir = directory(&[&sender]);
    assert!(matches!(
        open(&Policy::strongest(), &envelope, &recipient, &ctx(), &dir, VerifyAt::Now),
        Err(StrongError::Crypto(CryptoError::Refused(_)))
    ));
    let opened = open(&Policy::strongest().reading_old(), &envelope, &recipient, &ctx(), &dir, VerifyAt::Now).expect("opens");
    assert_eq!(opened.as_slice(), b"a key".as_slice());
}

#[test]
fn an_old_envelope_is_read_and_wrapped_strong_on_first_unlock() {
    let me = party(1, 1);
    let m = KeyBundle::generate(&mut SeededEntropy::from_u64(10)).expect("a member key");
    // The old wrap: the member key wrapped to the device with the envelope of algorithm 1 or 2, as
    // the programs wrote it until now.
    let old = wrap_member_key_to_device(
        &m,
        &me.bundle.public(),
        &member(),
        &me.device,
        &me.bundle.signer(),
        &mut SeededEntropy::from_u64(11),
    )
    .expect("an old wrap");
    let mut old_dir = MapDirectory::new();
    old_dir.insert_active(me.device, me.bundle.public().verify_key());
    let recipient_secret = me.bundle.recipient_secret();
    let old_ctx = ctx();

    let public = me.keys.public().expect("public");
    let new_ctx = ctx();
    let strong = upgrade(
        &Policy::strongest(),
        &ClassicSource { envelope: &old, me: &recipient_secret, ctx: &old_ctx, dir: &old_dir, at: VerifyAt::Now },
        &Target { to: &public.kem, ctx: &new_ctx },
        &Signer { device: &me.device, keys: &me.keys },
        &mut SeededEntropy::from_u64(12),
    )
    .expect("an upgrade");
    assert_eq!(strong.header().expect("a header").suite, STRONG_SUITE);

    let dir = directory(&[&me]);
    let opened = open(&Policy::strongest(), &strong, &me.keys, &new_ctx, &dir, VerifyAt::Now).expect("opens");
    assert_eq!(opened.as_slice(), m.to_plaintext().expose().as_slice());

    // The old envelope is not touched: it still opens as the old format.
    let classic = crate::member::open_member_key(&old, &me.bundle, &member(), &m.public(), &old_dir, VerifyAt::Now).expect("the old wrap opens");
    assert_eq!(classic.public(), m.public());

    // An old envelope that does not open is an error of its own, not a strong wrap of nothing.
    let stranger = party(3, 3);
    let stranger_secret = stranger.bundle.recipient_secret();
    let wrong = ClassicSource { envelope: &old, me: &stranger_secret, ctx: &old_ctx, dir: &old_dir, at: VerifyAt::Now };
    let failed = upgrade(
        &Policy::strongest(),
        &wrong,
        &Target { to: &public.kem, ctx: &new_ctx },
        &Signer { device: &me.device, keys: &me.keys },
        &mut SeededEntropy::from_u64(12),
    );
    assert!(matches!(failed, Err(StrongError::Classic(_))), "{failed:?}");
}

#[test]
fn a_recipient_without_an_ml_kem_seed_has_a_strong_key_too() {
    // A group key has an X25519 secret only. The strong key is derived from what there is.
    let kx = Secret::<32>::from_bytes([3u8; 32]);
    let pq = Secret::<64>::from_bytes([4u8; 64]);
    let (without, _) = kem_of(&RecipientSecret::new(&kx, None)).expect("a key without a seed");
    let (with, _) = kem_of(&RecipientSecret::new(&kx, Some(&pq))).expect("a key with a seed");
    assert_ne!(without, with);
    assert_eq!(without.suite, STRONG_SUITE);
    let (again, _) = kem_of(&RecipientSecret::new(&kx, None)).expect("the same key");
    assert_eq!(without, again);
    // The recipient of the old format and the strong one are not the same key.
    assert!(matches!(RecipientSecret::new(&kx, None).recipient(), Recipient::X25519(_)));
}

#[test]
fn the_entropy_error_of_the_seam_is_the_error_the_caller_gets() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let public = recipient.keys.public().expect("public");
    let context = ctx();
    let outcome = wrap(
        &Policy::strongest(),
        &Target { to: &public.kem, ctx: &context },
        b"a key",
        &Signer { device: &sender.device, keys: &sender.keys },
        &mut FailingEntropy::after(0),
    );
    assert_eq!(outcome, Err(StrongError::Entropy(EntropyError::Exhausted)));

    // Count the draws of one whole wrap, then let the source fail at the last byte: no envelope.
    let mut counted = SeededEntropy::from_u64(0);
    let whole = wrap(
        &Policy::strongest(),
        &Target { to: &public.kem, ctx: &context },
        b"a key",
        &Signer { device: &sender.device, keys: &sender.keys },
        &mut counted,
    );
    assert!(whole.is_ok());
    let drawn = counted.drawn();
    assert!(drawn > 100, "the sealing and the signing draw {drawn} bytes");
    let late = wrap(
        &Policy::strongest(),
        &Target { to: &public.kem, ctx: &context },
        b"a key",
        &Signer { device: &sender.device, keys: &sender.keys },
        &mut FailingEntropy::after(drawn - 1),
    );
    assert_eq!(late, Err(StrongError::Entropy(EntropyError::Exhausted)));
    let exact = wrap(
        &Policy::strongest(),
        &Target { to: &public.kem, ctx: &context },
        b"a key",
        &Signer { device: &sender.device, keys: &sender.keys },
        &mut FailingEntropy::after(drawn),
    );
    assert!(exact.is_ok());
}

#[test]
fn the_contexts_of_the_strong_lane_are_none_of_the_registered_ones() {
    let registered: Vec<&str> = CONTEXTS.iter().map(|c| c.as_str()).collect();
    for text in [KEM_SEED_CONTEXT, SIGN_SEED_CONTEXT] {
        assert!(!registered.contains(&text), "{text} is registered");
        assert!(text.starts_with("azlin 2026-12 "));
    }
    assert_ne!(KEM_SEED_CONTEXT, SIGN_SEED_CONTEXT);
}

// ---- the epoch chain ------------------------------------------------------------------------

fn space() -> SpaceId {
    SpaceId::from_bytes([9u8; 16])
}

/// The keys of epochs 1 to `count` of the test space.
fn epochs(count: u32) -> Vec<SpaceKey> {
    let mut ent = SeededEntropy::from_u64(40);
    let mut keys: Vec<SpaceKey> = Vec::new();
    let mut epoch = Epoch::FIRST;
    for _ in 0..count {
        let key = match keys.last() {
            None => SpaceKey::generate(&space(), epoch, DedupChoice::Fresh, None, &mut ent),
            Some(prev) => SpaceKey::generate(&space(), epoch, DedupChoice::Carry, Some(prev), &mut ent),
        }
        .expect("a space key");
        keys.push(key);
        epoch = epoch.next().expect("a next epoch");
    }
    keys
}

fn link(policy: &Policy, older: &SpaceKey, newer: &SpaceKey, writer: &Party) -> StrongEnvelope {
    chain_wrap(
        policy,
        older,
        newer,
        &space(),
        &Signer { device: &writer.device, keys: &writer.keys },
        &mut SeededEntropy::from_u64(41),
    )
    .expect("a chain link")
}

#[test]
fn a_chain_link_is_a_strong_envelope_and_opens_with_the_newer_key_only() {
    let policy = Policy::strongest();
    let writer = party(1, 1);
    let dir = directory(&[&writer]);
    let keys = epochs(3);
    let (first, second, third) = (&keys[0], &keys[1], &keys[2]);

    let l1 = link(&policy, first, second, &writer);
    assert_eq!(l1.header().expect("a header").suite, STRONG_SUITE);
    assert_eq!(l1.ctx(), &Ctx::chain(&space(), first.epoch));
    let opened = chain_open_link(&policy, second, &l1, &space(), &dir, VerifyAt::Now).expect("opens");
    assert_eq!(opened.to_plaintext().expose(), first.to_plaintext().expose());

    // The key of epoch 3 does not open the link of epoch 1: it is for the context of epoch 2.
    let outcome = chain_open_link(&policy, third, &l1, &space(), &dir, VerifyAt::Now);
    assert!(matches!(outcome, Err(StrongError::ChainOpen { because, .. }) if *because == StrongError::CtxMismatch));
    // The key of the older epoch does not open the link either: there is no way up.
    let outcome = chain_open_link(&policy, first, &l1, &space(), &dir, VerifyAt::Now);
    assert!(outcome.is_err());
}

#[test]
fn the_walk_reads_every_older_epoch_in_order_and_names_the_link_that_fails() {
    let policy = Policy::strongest();
    let writer = party(1, 1);
    let dir = directory(&[&writer]);
    let keys = epochs(4);
    let links: Vec<StrongEnvelope> = (0..3).map(|n| link(&policy, &keys[n], &keys[n + 1], &writer)).collect();

    // The order of the links does not matter.
    let shuffled = vec![links[1].clone(), links[2].clone(), links[0].clone()];
    let opened = chain_open(&policy, &keys[3], &shuffled, &space(), Epoch::FIRST, &dir, VerifyAt::Now).expect("the walk");
    assert_eq!(opened.len(), 3);
    for (found, want) in opened.iter().zip([&keys[2], &keys[1], &keys[0]]) {
        assert_eq!(found.epoch, want.epoch);
        assert_eq!(found.to_plaintext().expose(), want.to_plaintext().expose());
    }
    // `upto` stops the walk early.
    let two = Epoch::FIRST.next().expect("epoch 2");
    assert_eq!(chain_open(&policy, &keys[3], &links, &space(), two, &dir, VerifyAt::Now).expect("a short walk").len(), 2);
    assert!(chain_open(&policy, &keys[3], &links, &space(), keys[3].epoch, &dir, VerifyAt::Now).expect("no walk").is_empty());

    // A link that is missing is named by its epoch.
    let missing = vec![links[0].clone(), links[2].clone()];
    let outcome = chain_open(&policy, &keys[3], &missing, &space(), Epoch::FIRST, &dir, VerifyAt::Now);
    assert_eq!(outcome.err(), Some(StrongError::ChainLink { epoch: two, fault: LinkFault::Missing }));
    // Two different links for one epoch are refused, an identical copy counts once.
    let other = link(&policy, &keys[1], &keys[2], &party(5, 5));
    let doubled = vec![links[0].clone(), links[1].clone(), other, links[2].clone()];
    let outcome = chain_open(&policy, &keys[3], &doubled, &space(), Epoch::FIRST, &dir, VerifyAt::Now);
    assert_eq!(outcome.err(), Some(StrongError::ChainLink { epoch: two, fault: LinkFault::Duplicate }));
    let copy = vec![links[0].clone(), links[0].clone(), links[1].clone(), links[2].clone()];
    assert!(chain_open(&policy, &keys[3], &copy, &space(), Epoch::FIRST, &dir, VerifyAt::Now).is_ok());
    // `upto` above the newest epoch is refused before a link is opened.
    let above = chain_open(&policy, &keys[0], &links, &space(), keys[3].epoch, &dir, VerifyAt::Now);
    assert_eq!(above.err(), Some(StrongError::Key(KeyError::UptoAboveNewest)));
}

#[test]
fn a_link_of_a_writer_the_directory_has_revoked_is_refused_at_that_point() {
    let policy = Policy::strongest();
    let writer = party(1, 1);
    let keys = epochs(2);
    let l1 = link(&policy, &keys[0], &keys[1], &writer);
    let mut dir = directory(&[&writer]);
    dir.revoke(&writer.device);
    let outcome = chain_open_link(&policy, &keys[1], &l1, &space(), &dir, VerifyAt::Now);
    assert!(matches!(
        outcome,
        Err(StrongError::ChainOpen { because, .. }) if *because == StrongError::Directory(DirectoryError::Revoked)
    ));
}

#[test]
fn a_pair_that_is_no_rotation_is_refused_before_anything_is_drawn() {
    let policy = Policy::strongest();
    let writer = party(1, 1);
    let keys = epochs(3);
    let signer = Signer { device: &writer.device, keys: &writer.keys };
    // Backwards, a gap, and another space. The source has no bytes to give: nothing is drawn.
    let backwards = chain_wrap(&policy, &keys[1], &keys[0], &space(), &signer, &mut FailingEntropy::after(0));
    assert_eq!(backwards.err(), Some(StrongError::Key(KeyError::NotNextEpoch)));
    let gap = chain_wrap(&policy, &keys[0], &keys[2], &space(), &signer, &mut FailingEntropy::after(0));
    assert_eq!(gap.err(), Some(StrongError::Key(KeyError::NotNextEpoch)));
    let elsewhere = chain_wrap(&policy, &keys[0], &keys[1], &SpaceId::from_bytes([1u8; 16]), &signer, &mut FailingEntropy::after(0));
    assert_eq!(elsewhere.err(), Some(StrongError::Key(KeyError::WrongSpace)));
}
