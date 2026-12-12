//! C1 (wrap then open for algorithms 1 and 2), C9 (entropy discipline), C10 (the hybrid binds both
//! halves), C13 (the AEAD layer other algorithms reuse), and the two seams other lanes build on:
//! `seal_with_key`/`open_with_key` (W1-S15d) and `Recipient::wrap` (the P-6 default algorithm).
//!
//! Implements planning/architecture.md section 5.5 (Envelope v2, "every wrap").
//! Run with `--features test-support` (the test doubles) and, for algorithm 2, `pq`.

#![cfg(feature = "test-support")]
#![allow(unused_imports, dead_code)]

mod envelope_common;

use std::collections::HashSet;

use azlin_keys::derive::ENVELOPE_ALG2_KEY;
use azlin_keys::envelope::combiner::{combine, Transcript};
use azlin_keys::envelope::{
    open_under, open_with_key, seal_under, seal_with_key, wrap_hybrid, wrap_x25519, Alg, Ctx,
    Envelope, Header, OpenError, Params, Recipient, RecipientHybrid, RecipientX25519,
    RecoveryMethod, WrapError, KEM_CT_LEN, MAX_PLAINTEXT, NONCE_LEN, PQ_KEY_LEN, TAG_LEN,
};
use azlin_keys::{
    Entropy, EntropyError, FailingEntropy, MemberId, Secret, SeededEntropy, VerifyAt,
};
use envelope_common::{pat, pat16, pat32, Fixture, ScriptedEntropy};
use zeroize::Zeroizing;

const SIZES: [usize; 7] = [0, 1, 31, 32, 64, 1000, 65536];

fn plaintext_of(size: usize) -> Vec<u8> {
    (0..size)
        .map(|i| i.wrapping_mul(7).wrapping_add(3) as u8)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// C1
// ---------------------------------------------------------------------------------------------

#[test]
fn c1_alg1_roundtrip_for_every_size() {
    let f = Fixture::new(1);
    for (i, &size) in SIZES.iter().enumerate() {
        let plaintext = plaintext_of(size);
        let mut ent = SeededEntropy::from_u64(1000 + i as u64);
        let env = wrap_x25519(
            &f.me.recipient_x25519(),
            &f.ctx,
            &plaintext,
            &f.device,
            &f.signer,
            &mut ent,
        )
        .expect("a wrap of algorithm 1");
        assert_eq!(env.alg, Alg::X25519SealedBox);
        assert!(env.epk.is_some() && env.kem_ct.is_none());
        assert_eq!(env.rcpt, f.me.x25519_id());
        assert_eq!(env.ct.len(), size + TAG_LEN, "ciphertext = plaintext + tag");
        assert_eq!(
            ent.drawn(),
            32 + NONCE_LEN,
            "the ephemeral key, then the nonce"
        );

        // `open` returns the plaintext in a zeroizing buffer (the type is part of the check).
        let opened: Zeroizing<Vec<u8>> = f.open(&env).expect("the envelope opens");
        assert_eq!(opened.as_slice(), plaintext.as_slice(), "size {size}");

        // The same through the bytes of the wire.
        let bytes = env.to_cbor().expect("the bytes");
        let again = Envelope::from_cbor(&bytes).expect("the bytes read back");
        assert_eq!(again, env, "size {size}");
        assert_eq!(
            f.open(&again).expect("opens").as_slice(),
            plaintext.as_slice()
        );
    }
}

#[cfg(feature = "pq")]
#[test]
fn c1_alg2_roundtrip_for_every_size() {
    let f = Fixture::new(2);
    assert_eq!(f.me.pq_public().map(<[u8]>::len), Some(PQ_KEY_LEN));
    for (i, &size) in SIZES.iter().enumerate() {
        let plaintext = plaintext_of(size);
        let mut ent = SeededEntropy::from_u64(2000 + i as u64);
        let env = wrap_hybrid(
            &f.me.recipient_hybrid().expect("an ML-KEM key"),
            &f.ctx,
            &plaintext,
            &f.device,
            &f.signer,
            &mut ent,
        )
        .expect("a wrap of algorithm 2");
        assert_eq!(env.alg, Alg::X25519MlKem768);
        assert!(env.epk.is_some());
        assert_eq!(env.kem_ct.as_ref().map(Vec::len), Some(KEM_CT_LEN));
        assert_eq!(env.rcpt, f.me.hybrid_id().expect("a hybrid id"));
        assert_eq!(env.ct.len(), size + TAG_LEN);
        assert_eq!(
            ent.drawn(),
            32 + 32 + NONCE_LEN,
            "the ephemeral key, the ML-KEM message, then the nonce"
        );

        let opened: Zeroizing<Vec<u8>> = f.open(&env).expect("the envelope opens");
        assert_eq!(opened.as_slice(), plaintext.as_slice(), "size {size}");

        let bytes = env.to_cbor().expect("the bytes");
        let again = Envelope::from_cbor(&bytes).expect("the bytes read back");
        assert_eq!(again, env, "size {size}");
        assert_eq!(
            f.open(&again).expect("opens").as_slice(),
            plaintext.as_slice()
        );
    }
}

/// The plaintext limit is exact: a wrap at `MAX_PLAINTEXT` survives the wire and opens, one byte
/// more is refused before any draw, and the node's limit refuses the biggest wrap as a stored wrap.
#[test]
fn c1_the_plaintext_limit_is_exact_and_the_biggest_wrap_survives_the_wire() {
    let f = Fixture::new(1);
    let plaintext = vec![0x5au8; MAX_PLAINTEXT];
    let mut ent = SeededEntropy::from_u64(1);
    let env = wrap_x25519(
        &f.me.recipient_x25519(),
        &f.ctx,
        &plaintext,
        &f.device,
        &f.signer,
        &mut ent,
    )
    .expect("a wrap at the limit");
    assert_eq!(env.ct.len(), MAX_PLAINTEXT + TAG_LEN);
    let bytes = env.to_cbor().expect("the bytes of the biggest wrap");
    let again = Envelope::from_cbor(&bytes).expect("the reader accepts the biggest wrap");
    assert_eq!(again, env);
    assert_eq!(
        f.open(&again).expect("opens").as_slice(),
        plaintext.as_slice()
    );
    assert_eq!(
        azlin_keys::envelope::check_shape(&bytes).err(),
        Some(azlin_keys::envelope::EnvelopeError::TooLarge)
    );
    let mut ent = SeededEntropy::from_u64(2);
    let too_big = vec![0u8; MAX_PLAINTEXT + 1];
    assert_eq!(
        wrap_x25519(
            &f.me.recipient_x25519(),
            &f.ctx,
            &too_big,
            &f.device,
            &f.signer,
            &mut ent
        )
        .err(),
        Some(WrapError::PlaintextTooLarge)
    );
    assert_eq!(ent.drawn(), 0, "refused before any draw");
}

/// Without the feature `pq` algorithm 2 is `Unsupported`, before any entropy is drawn, and an
/// envelope of algorithm 2 is `Unsupported` to open: there is no silent fallback to algorithm 1.
#[cfg(not(feature = "pq"))]
#[test]
fn c1_alg2_is_unsupported_without_the_feature() {
    let f = Fixture::new(2);
    let recipient = RecipientHybrid {
        kx: pat32(0x31),
        pq: vec![0u8; PQ_KEY_LEN],
    };
    let mut ent = SeededEntropy::from_u64(1);
    let r = wrap_hybrid(&recipient, &f.ctx, b"key", &f.device, &f.signer, &mut ent);
    assert_eq!(r.err(), Some(WrapError::Unsupported(Alg::X25519MlKem768)));
    assert_eq!(ent.drawn(), 0, "refused before any draw");
    assert!(f.me.pq_public().is_none(), "no ML-KEM key can be computed");
    assert!(f.me.has_ml_kem_seed(), "but the recipient kept its seed");
    assert!(f.me.recipient_hybrid().is_none());
    assert_eq!(
        f.me.recipient(),
        Recipient::X25519(f.me.recipient_x25519()),
        "a recipient without a computable ML-KEM key is an X25519 recipient"
    );
}

// ---------------------------------------------------------------------------------------------
// C9: entropy discipline
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// C10: the hybrid binds both halves
// ---------------------------------------------------------------------------------------------

/// The combiner is the documented formula over the documented parts, and each part alone
/// changes the key.
#[test]
fn c10_the_combiner_binds_both_halves_and_every_public_value() {
    let ss_mlkem = Secret::<32>::from_bytes(pat32(0x01));
    let ss_x25519 = Secret::<32>::from_bytes(pat32(0x02));
    let kem_ct = pat(0x03, KEM_CT_LEN);
    let epk = pat32(0x04);
    let rcpt_kx = pat32(0x05);
    let pq = pat(0x06, PQ_KEY_LEN);
    let base = combine(
        &ss_mlkem,
        &ss_x25519,
        &Transcript {
            kem_ct: &kem_ct,
            epk: &epk,
            rcpt_kx: &rcpt_kx,
            pq: &pq,
        },
    );

    // The formula of the brief, computed by hand with BLAKE3.
    let mut material = Vec::new();
    material.extend(pat(0x01, 32));
    material.extend(pat(0x02, 32));
    material.extend(&kem_ct);
    material.extend(epk);
    material.extend(rcpt_kx);
    material.extend(azul_crypto::hash::blake3_256(&pq));
    let want = *azul_crypto::kdf::blake3_derive_key(ENVELOPE_ALG2_KEY.as_str(), &material);
    assert_eq!(
        base.expose(),
        &want,
        "the combiner is the documented formula"
    );

    // Replacing ONE input changes the key.
    let other_secret = Secret::<32>::from_bytes(pat32(0x99));
    let mut other_kem_ct = kem_ct.clone();
    other_kem_ct[0] ^= 1;
    let mut other_epk = epk;
    other_epk[31] ^= 0x80;
    let mut other_kx = rcpt_kx;
    other_kx[0] ^= 1;
    let mut other_pq = pq.clone();
    other_pq[1183] ^= 1;
    let transcript = |kem_ct: &[u8],
                      epk: &[u8; 32],
                      kx: &[u8; 32],
                      pq: &[u8],
                      mlkem: &Secret<32>,
                      x: &Secret<32>| {
        combine(
            mlkem,
            x,
            &Transcript {
                kem_ct,
                epk,
                rcpt_kx: kx,
                pq,
            },
        )
    };
    let variants = [
        (
            "the ML-KEM half",
            transcript(&kem_ct, &epk, &rcpt_kx, &pq, &other_secret, &ss_x25519),
        ),
        (
            "the X25519 half",
            transcript(&kem_ct, &epk, &rcpt_kx, &pq, &ss_mlkem, &other_secret),
        ),
        (
            "the KEM ciphertext",
            transcript(&other_kem_ct, &epk, &rcpt_kx, &pq, &ss_mlkem, &ss_x25519),
        ),
        (
            "the ephemeral key",
            transcript(&kem_ct, &other_epk, &rcpt_kx, &pq, &ss_mlkem, &ss_x25519),
        ),
        (
            "the recipient's X25519 key",
            transcript(&kem_ct, &epk, &other_kx, &pq, &ss_mlkem, &ss_x25519),
        ),
        (
            "the recipient's ML-KEM key",
            transcript(&kem_ct, &epk, &rcpt_kx, &other_pq, &ss_mlkem, &ss_x25519),
        ),
        (
            "the two halves swapped",
            transcript(&kem_ct, &epk, &rcpt_kx, &pq, &ss_x25519, &ss_mlkem),
        ),
    ];
    for (what, key) in &variants {
        assert!(!key.ct_eq(&base), "changing {what} left the key unchanged");
    }
}

/// Corrupting the KEM ciphertext of a correctly signed envelope gives `Auth`: ML-KEM rejects
/// implicitly (a pseudorandom secret, no error and no panic), so the AEAD is what fails, with
/// the one word every AEAD failure has.
#[cfg(feature = "pq")]
#[test]
fn c10_a_corrupted_kem_ciphertext_is_auth_and_nothing_else() {
    let f = Fixture::new(12);
    let env = f.wrap2(b"a space key", 3);
    assert!(f.open(&env).is_ok());
    for position in [0usize, 1, 31, 32, 543, 544, 1086, 1087] {
        for bit in [0u8, 3, 7] {
            let mut bad = env.clone();
            bad.kem_ct.as_mut().expect("a kem_ct")[position] ^= 1 << bit;
            // Signed again by the legitimate device, so that only the cipher can refuse it.
            bad.sign(&f.signer).expect("signs");
            assert_eq!(
                f.open(&bad).err(),
                Some(OpenError::Auth),
                "kem_ct byte {position} bit {bit}"
            );
        }
    }
}

/// A recipient is its two keys together: another ML-KEM seed under the same X25519 key is
/// another `rcpt`, and an envelope of algorithm 2 is not for it.
#[cfg(feature = "pq")]
#[test]
fn c10_the_recipient_is_both_keys_together() {
    let f = Fixture::new(14);
    let env = f.wrap2(b"a space key", 4);
    let same_kx_other_pq = azlin_keys::envelope::RecipientSecret::new(
        &Secret::from_bytes(pat32(14)),
        Some(&Secret::from_bytes(envelope_common::pat64(0xc0))),
    );
    assert_eq!(same_kx_other_pq.kx_public(), f.me.kx_public());
    assert_ne!(same_kx_other_pq.hybrid_id(), f.me.hybrid_id());
    assert_eq!(
        azlin_keys::envelope::open(&env, &same_kx_other_pq, &f.ctx, &f.dir, VerifyAt::Now).err(),
        Some(OpenError::NotForMe)
    );
    // A recipient with no ML-KEM seed at all.
    let x25519_only =
        azlin_keys::envelope::RecipientSecret::new(&Secret::from_bytes(pat32(14)), None);
    assert!(x25519_only.hybrid_id().is_none() && x25519_only.recipient_hybrid().is_none());
    assert_eq!(
        azlin_keys::envelope::open(&env, &x25519_only, &f.ctx, &f.dir, VerifyAt::Now).err(),
        Some(OpenError::NotForMe)
    );
}

// ---------------------------------------------------------------------------------------------
// C13: the AEAD layer
// ---------------------------------------------------------------------------------------------

#[test]
fn c13_seal_under_and_open_under_roundtrip_and_bind_the_associated_data() {
    let key = Secret::<32>::from_bytes(pat32(0x42));
    let ad = b"the associated data";
    let mut ent = SeededEntropy::from_u64(5);
    let (nonce, ct) = seal_under(&key, ad, b"plaintext", &mut ent).expect("seals");
    assert_eq!(ent.drawn(), NONCE_LEN, "exactly one nonce is drawn");
    assert_eq!(ct.len(), b"plaintext".len() + TAG_LEN);

    // The nonce is the first 24 bytes of the seam's stream.
    let mut same_stream = SeededEntropy::from_u64(5);
    let mut expect = [0u8; NONCE_LEN];
    same_stream.fill(&mut expect).expect("draws");
    assert_eq!(nonce, expect, "the nonce comes from the seam");

    let opened = open_under(&key, ad, &nonce, &ct).expect("opens");
    assert_eq!(opened.as_slice(), b"plaintext");

    // A flipped byte of the associated data fails; so does a changed length.
    for i in 0..ad.len() {
        let mut bad = ad.to_vec();
        bad[i] ^= 1;
        assert_eq!(
            open_under(&key, &bad, &nonce, &ct).err(),
            Some(OpenError::Auth),
            "ad byte {i}"
        );
    }
    assert_eq!(
        open_under(&key, &ad[..ad.len() - 1], &nonce, &ct).err(),
        Some(OpenError::Auth)
    );
    assert_eq!(
        open_under(&key, b"", &nonce, &ct).err(),
        Some(OpenError::Auth)
    );
    // A flipped bit of the ciphertext, the nonce, or the key; a ciphertext too short for a tag.
    for bit in 0..ct.len() * 8 {
        let mut bad = ct.clone();
        bad[bit / 8] ^= 1 << (bit % 8);
        assert_eq!(
            open_under(&key, ad, &nonce, &bad).err(),
            Some(OpenError::Auth),
            "ct bit {bit}"
        );
    }
    for bit in 0..NONCE_LEN * 8 {
        let mut bad = nonce;
        bad[bit / 8] ^= 1 << (bit % 8);
        assert_eq!(
            open_under(&key, ad, &bad, &ct).err(),
            Some(OpenError::Auth),
            "nonce bit {bit}"
        );
    }
    let wrong = Secret::<32>::from_bytes(pat32(0x43));
    assert_eq!(
        open_under(&wrong, ad, &nonce, &ct).err(),
        Some(OpenError::Auth)
    );
    assert_eq!(
        open_under(&key, ad, &nonce, &ct[..TAG_LEN - 1]).err(),
        Some(OpenError::Auth)
    );
    assert_eq!(
        open_under(&key, ad, &nonce, &[]).err(),
        Some(OpenError::Auth)
    );
}

#[test]
fn c13_seal_under_takes_its_nonce_from_the_seam_and_fails_without_one() {
    let key = Secret::<32>::from_bytes(pat32(0x42));
    for good in 0..NONCE_LEN {
        let mut ent = FailingEntropy::after(good);
        assert_eq!(
            seal_under(&key, b"ad", b"plaintext", &mut ent).err(),
            Some(WrapError::Entropy(EntropyError::Exhausted)),
            "{good} good bytes"
        );
    }
    // An empty plaintext is a ciphertext of one tag.
    let mut ent = SeededEntropy::from_u64(6);
    let (_, ct) = seal_under(&key, b"ad", b"", &mut ent).expect("seals");
    assert_eq!(ct.len(), TAG_LEN);
    // The limit is checked before any draw.
    let mut ent = SeededEntropy::from_u64(7);
    let too_big = vec![0u8; MAX_PLAINTEXT + 1];
    assert_eq!(
        seal_under(&key, b"ad", &too_big, &mut ent).err(),
        Some(WrapError::PlaintextTooLarge)
    );
    assert_eq!(ent.drawn(), 0);
    let at_limit = vec![0u8; MAX_PLAINTEXT];
    let mut ent = SeededEntropy::from_u64(7);
    assert!(seal_under(&key, b"ad", &at_limit, &mut ent).is_ok());
}

// ---------------------------------------------------------------------------------------------
// The seams of S15d (`seal_with_key`) and S15c1 (`Recipient::wrap`)
// ---------------------------------------------------------------------------------------------

fn argon2id_header(f: &Fixture) -> Header {
    Header {
        alg: Alg::Argon2id,
        rcpt: f.me.x25519_id(),
        epk: None,
        kem_ct: None,
        params: Params::Argon2id {
            salt: pat16(0x11),
            m_kib: 8192,
            t: 2,
            p: 1,
        },
        ctx: Ctx::recovery(&MemberId::from_bytes(pat16(0x72)), RecoveryMethod::Code),
        signer: f.device,
    }
}

#[test]
fn c13_seal_with_key_makes_signed_envelopes_that_bind_the_parameters() {
    let f = Fixture::new(15);
    let key = Secret::<32>::from_bytes(pat32(0xee));
    let header = argon2id_header(&f);
    let mut ent = SeededEntropy::from_u64(8);
    let env = seal_with_key(&header, &key, b"a member key", &f.signer, &mut ent).expect("seals");
    assert_eq!(env.alg, Alg::Argon2id);
    assert_eq!(env.params, header.params);
    assert!(env.epk.is_none() && env.kem_ct.is_none());
    assert_eq!(ent.drawn(), NONCE_LEN);
    // The header the lane built is the associated data the envelope carries.
    assert_eq!(
        env.header_ad().expect("ad"),
        header.header_ad().expect("ad")
    );

    let opened = open_with_key(&env, &key, &header.ctx, &f.dir, VerifyAt::Now).expect("opens");
    assert_eq!(opened.as_slice(), b"a member key");
    // Through the bytes of the wire.
    let again = Envelope::from_cbor(&env.to_cbor().expect("bytes")).expect("reads");
    assert_eq!(again, env);

    // A wrong key, a wrong context.
    let wrong = Secret::<32>::from_bytes(pat32(0xef));
    assert_eq!(
        open_with_key(&env, &wrong, &header.ctx, &f.dir, VerifyAt::Now).err(),
        Some(OpenError::Auth)
    );
    let other_ctx = Ctx::recovery(&MemberId::from_bytes(pat16(0x72)), RecoveryMethod::Prf);
    assert_eq!(
        open_with_key(&env, &key, &other_ctx, &f.dir, VerifyAt::Now).err(),
        Some(OpenError::CtxMismatch)
    );
    // The parameters are signed AND part of the associated data: changed and signed again by the
    // legitimate device, the cipher alone refuses it (a lowered Argon2id cost is not a way in).
    let mut cheaper = env.clone();
    if let Params::Argon2id { t, .. } = &mut cheaper.params {
        *t = 1;
    }
    assert_eq!(
        open_with_key(&cheaper, &key, &header.ctx, &f.dir, VerifyAt::Now).err(),
        Some(OpenError::BadSignature)
    );
    cheaper.sign(&f.signer).expect("signs");
    assert_eq!(
        open_with_key(&cheaper, &key, &header.ctx, &f.dir, VerifyAt::Now).err(),
        Some(OpenError::Auth)
    );
}

#[test]
fn c13_the_keyed_functions_refuse_algorithms_1_and_2() {
    let f = Fixture::new(16);
    let key = Secret::<32>::from_bytes(pat32(0xee));
    for alg in [Alg::X25519SealedBox, Alg::X25519MlKem768] {
        let header = Header {
            alg,
            ..argon2id_header(&f)
        };
        let mut ent = SeededEntropy::from_u64(9);
        assert_eq!(
            seal_with_key(&header, &key, b"key", &f.signer, &mut ent).err(),
            Some(WrapError::WrongAlg(alg))
        );
        assert_eq!(ent.drawn(), 0);
    }
    let env = f.wrap1(b"key", 10);
    assert_eq!(
        open_with_key(&env, &key, &f.ctx, &f.dir, VerifyAt::Now).err(),
        Some(OpenError::WrongAlg(Alg::X25519SealedBox))
    );
}
