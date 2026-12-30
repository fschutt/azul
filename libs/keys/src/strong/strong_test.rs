//! The strong lane: keys from the seeds, the envelope of suite 3, the signature set, the refusals and
//! the sizes. The keys are made from fixed seeds and are throw-away test keys.

use super::check::Expected;
use super::*;
use crate::derive::CONTEXTS;
use crate::ids::{Epoch, MemberId};
use crate::seam::{FailingEntropy, SeededEntropy};
use azul_crypto::kem::kem_keygen_from_seed;
use azul_crypto::policy::PeerRule;
use azul_crypto::registry::SUITE_HYBRID_768;

/// A fixed time for the peer rules: 2027-01-15.
const NOW: u64 = 1_800_000_000;

fn ctx() -> Ctx {
    Ctx { of: Holds::Person(MemberId::from_bytes([7u8; 16])), epoch: Epoch::FIRST, key: KeyId::from_bytes([6u8; 32]) }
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

/// What a server does with an envelope from `from` to `to`, and then the reader.
fn check_and_open(policy: &Policy, envelope: &StrongEnvelope, from: &Party, to: &Party) -> Result<Zeroizing<Vec<u8>>, StrongError> {
    let to_id = KeyId::of_kem(&to.keys.public().expect("public keys").kem);
    let signed_by = from.keys.public().expect("public keys").verify;
    envelope.check(policy, &Expected { ctx: &ctx(), to: &to_id, signer: &from.device, keys: &signed_by })?;
    unseal(policy, envelope, &ctx(), to.keys.kem_secret())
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
fn the_strong_keys_are_the_same_on_every_run_and_keep_the_ed25519_key() {
    let a = party(1, 1);
    let again = party(1, 1);
    assert_eq!(a.keys.public().expect("public"), again.keys.public().expect("public"));
    let other = party(2, 2);
    assert_ne!(a.keys.public().expect("public").kem, other.keys.public().expect("public").kem);

    // The Ed25519 half is the key that the bundle has.
    let public = a.keys.public().expect("public");
    assert_eq!(public.verify.parts.len(), 2);
    let first = public.verify.parts.first().expect("a first part");
    assert_eq!(first.public.as_slice(), a.bundle.signer().verify_key().as_bytes().as_slice());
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
    assert_eq!(bytes.len(), 4 + 1 + 16 + 2 + ctx().to_string().len() + 4 + 1765 + 4 + 4765);

    let header = envelope.header().expect("a header");
    assert_eq!(header.suite, STRONG_SUITE);
    assert_eq!(envelope.rcpt().expect("a key id"), recipient.keys.public().expect("public").kem.key_id());
    assert_eq!(envelope.signer(), &sender.device);
    assert_eq!(envelope.ctx(), &ctx());

    let opened = check_and_open(&Policy::strongest(), &envelope, &sender, &recipient).expect("opens");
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
    let opened = check_and_open(&policy, &decoded, &sender, &recipient).expect("opens");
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
    let at = 4 + 1 + 16 + 2 + ctx().to_string().len();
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
fn another_recipient_does_not_open() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let stranger = party(3, 3);
    let envelope = seal_to_party(&sender, &recipient, b"a key");
    assert_eq!(
        refusal(unseal(&Policy::strongest(), &envelope, &ctx(), stranger.keys.kem_secret())),
        StrongError::Crypto(CryptoError::WrongKey)
    );
    assert_eq!(refusal(check_and_open(&Policy::strongest(), &envelope, &sender, &stranger)), StrongError::OtherRecipient);
}

#[test]
fn an_altered_body_passes_no_server_and_opens_for_nobody() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let mut envelope = seal_to_party(&sender, &recipient, b"a key");
    let last = envelope.sealed.len() - 1;
    flip(&mut envelope.sealed, last);
    assert_eq!(refusal(check_and_open(&Policy::strongest(), &envelope, &sender, &recipient)), StrongError::Unverified(Reason::BadSignature));
    let opened = unseal(&Policy::strongest(), &envelope, &ctx(), recipient.keys.kem_secret());
    assert!(matches!(refusal(opened), StrongError::Crypto(_)));
}

#[test]
fn each_half_of_the_signature_set_is_needed() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    for index in 0..2 {
        let mut envelope = seal_to_party(&sender, &recipient, b"a key");
        let record = envelope.sigs.records.get_mut(index).expect("a record");
        flip(&mut record.bytes, 3);
        assert_eq!(
            refusal(check_and_open(&Policy::strongest(), &envelope, &sender, &recipient)),
            StrongError::Unverified(Reason::BadSignature),
            "record {index}"
        );
    }
    // A set with the post-quantum record taken away is no set of suite 3.
    let mut envelope = seal_to_party(&sender, &recipient, b"a key");
    envelope.sigs.records.truncate(1);
    assert_eq!(
        refusal(check_and_open(&Policy::strongest(), &envelope, &sender, &recipient)),
        StrongError::Unverified(Reason::MissingComponent)
    );
}

/// A server on the way changes one bit. The next one takes none of these envelopes, and what is inside is still opened by
/// nobody when the bit is in the name of the key or in what is sealed.
#[test]
fn a_changed_bit_anywhere_is_found() {
    let (sender, recipient) = (party(1, 1), party(2, 2));
    let policy = Policy::strongest();
    let envelope = seal_to_party(&sender, &recipient, b"a key");
    let good = envelope.to_bytes();
    let to = KeyId::of_kem(&recipient.keys.public().expect("public keys").kem);
    let signed_by = sender.keys.public().expect("public keys").verify;
    let ctx = ctx();
    let expected = Expected { ctx: &ctx, to: &to, signer: &sender.device, keys: &signed_by };
    assert_eq!(envelope.check(&policy, &expected), Ok(()));

    // The name of the key and what is sealed: after magic 4, version 1 and signer 16.
    let inside = 21..21 + 2 + ctx.to_string().len() + 4 + envelope.sealed_len();
    // Every byte of the short fields, and every 61st of the long ones.
    let (heads, tails) = (0..inside.start + 160, inside.end - 40..inside.end + 90);
    let mut read = 0;
    for at in (0..good.len()).filter(|at| heads.contains(at) || tails.contains(at) || at % 61 == 0) {
        let mut bytes = good.clone();
        bytes[at] ^= 1 << (at % 8);
        let Ok(changed) = StrongEnvelope::from_bytes(&policy, &bytes) else { continue };
        read += 1;
        assert!(changed.check(&policy, &expected).is_err(), "a server takes it with byte {at} changed");
        if inside.contains(&at) {
            assert!(unseal(&policy, &changed, &ctx, recipient.keys.kem_secret()).is_err(), "it opens with byte {at} changed");
        }
    }
    assert!(read > 100, "only {read} of them were read at all");
}

/// The same keys sign the log, and one signature never stands for another thing. *Example.* A device signs a text that
/// somebody else has chosen, for a list. Nobody can put this signature beside an envelope.
#[test]
fn a_signature_for_something_else_is_none_for_an_envelope() {
    let (sender, recipient) = (party(1, 1), party(2, 2));
    let mut envelope = seal_to_party(&sender, &recipient, b"a key");
    let message = signed_message(&envelope.signer, &envelope.ctx, &envelope.sealed);
    let mut sign_for = |domain: &str| {
        let mut ent = SeededEntropy::from_u64(5);
        envelope.sigs = sig::sign(&Policy::strongest(), &sender.keys.sign, domain, &message, &mut EntropyRng::new(&mut ent)).expect("signs");
        check_and_open(&Policy::strongest(), &envelope, &sender, &recipient).map(|_| ())
    };
    assert_eq!(sign_for(STRONG_ENVELOPE_DOMAIN), Ok(()));
    for other in ["azlin-log-record-v1", "azlin-strong-envelope-v2", ""] {
        assert!(sign_for(other).is_err(), "{other:?}");
    }
}

/// A thief has the phone of Anna. He cannot make her other devices crash with what he seals: every envelope that its keys
/// have signed is opened or refused.
#[test]
fn rubbish_that_a_device_has_signed_is_refused_and_stops_no_program() {
    let (thief, anna) = (party(1, 1), party(2, 2));
    let policy = Policy::strongest();
    let good = seal_to_party(&thief, &anna, b"a key");
    let mut bodies: Vec<Vec<u8>> = Vec::new();
    // The header stays, so that Anna's key is asked. The key of the sender is no point, or all of the rest is chance.
    let mut dice = SeededEntropy::from_u64(41);
    let whole = good.sealed_len();
    for (from, to) in [(24, 121), (25, 121), (121, 1689), (24, whole)] {
        let mut zeroes = good.sealed.clone();
        zeroes[from..to].fill(0);
        let mut chance = good.sealed.clone();
        dice.fill(&mut chance[from..to]).expect("bytes");
        bodies.extend([zeroes, chance]);
    }
    for length in [24, 25, 120, 121, 1689, 1713, 1717, whole - 1] {
        bodies.push(good.sealed[..length].to_vec());
    }
    let mut longer = good.sealed.clone();
    longer.push(0);
    bodies.push(longer);
    for (number, sealed) in bodies.into_iter().enumerate() {
        let mut envelope = StrongEnvelope { sealed, ..good.clone() };
        let message = signed_message(&envelope.signer, &envelope.ctx, &envelope.sealed);
        let mut ent = SeededEntropy::from_u64(5);
        envelope.sigs =
            sig::sign(&policy, &thief.keys.sign, STRONG_ENVELOPE_DOMAIN, &message, &mut EntropyRng::new(&mut ent)).expect("signs");
        let why = refusal(unseal(&policy, &envelope, &ctx(), anna.keys.kem_secret()));
        assert_eq!(why.fault(), Fault::Envelope, "body {number}: {why}");
    }
}

#[test]
fn another_signer_is_no_signer_of_this_envelope() {
    let sender = party(1, 1);
    let recipient = party(2, 2);
    let other = party(4, 4);
    let mut envelope = seal_to_party(&sender, &recipient, b"a key");
    // The envelope says the other device signed: the signature is not over that signer, and the
    // other device's keys do not know the key ids of the records.
    envelope.signer = other.device;
    assert_eq!(refusal(check_and_open(&Policy::strongest(), &envelope, &sender, &recipient)), StrongError::OtherSigner);
    let outcome = check_and_open(&Policy::strongest(), &envelope, &other, &recipient);
    assert!(matches!(outcome, Err(StrongError::Unverified(_))), "{outcome:?}");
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

    assert_eq!(
        refusal(check_and_open(&Policy::strongest(), &envelope, &sender, &recipient)),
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

    // The reader accepts suite 2 only when its policy says so.
    assert!(matches!(
        unseal(&Policy::strongest(), &envelope, &ctx(), &weak_secret),
        Err(StrongError::Crypto(CryptoError::Refused(_)))
    ));
    let opened = unseal(&Policy::strongest().reading_old(), &envelope, &ctx(), &weak_secret).expect("opens");
    assert_eq!(opened.as_slice(), b"a key".as_slice());
}

/// The rule from the seeds to the keys, written down a second time. With another rule, nobody would open what is sealed to
/// him, and no entry that he has signed would count.
#[test]
fn the_keys_come_from_the_seeds_by_the_rule_that_is_written_down() {
    let (sign, first, second) = ([2u8; 32], [3u8; 32], [4u8; 64]);
    let keys_of = |second: Option<&Secret<64>>| {
        let keys = StrongKeys::from_seeds(&Secret::from_bytes(sign), &Secret::from_bytes(first), second).expect("keys");
        keys.public().expect("public halves")
    };
    let opens = |seeds: &[u8]| {
        let seed = blake3_derive_key("azlin 2026-12 strong kem seed v1", seeds);
        kem_keygen_from_seed(STRONG_SUITE, &seed).expect("a key pair").0
    };
    let both = keys_of(Some(&Secret::from_bytes(second)));
    assert_eq!(both.kem, opens(&[first.as_slice(), second.as_slice()].concat()));
    assert_eq!(keys_of(None).kem, opens(&first), "one seed is enough, and it gives another key");

    let post_quantum = blake3_derive_key("azlin 2026-12 strong ml-dsa seed v1", &sign);
    let signs = SigningKeys::from_bytes(STRONG_SUITE, &[sign.as_slice(), post_quantum.as_slice()].concat()).expect("keys");
    assert_eq!(both.verify, signs.verify_keys());

    let bundle = KeyBundle::from_plaintext(&[sign.as_slice(), first.as_slice(), second.as_slice()].concat()).expect("128 bytes");
    assert_eq!(StrongKeys::from_bundle(&bundle).expect("keys").public().expect("public halves"), both);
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

#[test]
fn a_public_key_that_is_none_is_named_and_no_envelope_is_made() {
    // The stolen phone added a "tablet" whose key is no point of the curve.
    let sender = party(1, 1);
    let mut tablet = party(2, 2).keys.public().expect("public").kem;
    flip(&mut tablet.bytes, 0);
    let outcome = wrap(
        &Policy::strongest(),
        &Target { to: &tablet, ctx: &ctx() },
        b"a key",
        &Signer { device: &sender.device, keys: &sender.keys },
        &mut SeededEntropy::from_u64(1),
    );
    assert_eq!(outcome, Err(StrongError::BadReceiver { to: KeyId::of_kem(&tablet) }));
}

#[test]
fn an_envelope_is_to_blame_only_for_what_is_in_it() {
    let (sender, receiver) = (party(1, 1), party(2, 2));
    let to = receiver.keys.public().expect("public").kem;
    let policy = Policy::strongest();
    let signer = Signer { device: &sender.device, keys: &sender.keys };
    let good = wrap(&policy, &Target { to: &to, ctx: &ctx() }, b"a key", &signer, &mut SeededEntropy::from_u64(1)).expect("sealed");
    let fault = |envelope: &StrongEnvelope, policy: &Policy| {
        unseal(policy, envelope, &ctx(), receiver.keys.kem_secret()).map_err(|why| why.fault()).err()
    };
    assert_eq!(fault(&good, &policy), None);

    let mut rubbish = good.clone();
    let last = rubbish.sealed.len() - 1;
    rubbish.sealed[last] ^= 1;
    assert_eq!(fault(&rubbish, &policy), Some(Fault::Envelope));
    rubbish.sealed.truncate(last);
    assert_eq!(fault(&rubbish, &policy), Some(Fault::Envelope));
    let other_key = StrongError::Key(KeyError::BundleMismatch);
    assert_eq!(other_key.fault(), Fault::Envelope);

    // An app of last year does not know the suite of an envelope of today. The person installs the new one, and it opens.
    // The bytes are counted in the head of an envelope: 4 is the layout, 5 and 6 are the suite, 23 are the flags.
    for (byte, unknown) in [(4, 9), (6, 0x7f), (23, 1)] {
        let mut newer = good.clone();
        newer.sealed[byte] = unknown;
        assert_eq!(fault(&newer, &policy), Some(Fault::Elsewhere), "byte {byte}");
    }
    assert_eq!(StrongError::Entropy(EntropyError::Os).fault(), Fault::Elsewhere);
}
