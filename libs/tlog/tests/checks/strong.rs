//! S1-S12: the strong note types (CRYPTO-38). A strong signature is a signature set of `azlin-crypto`: suite 3 signs
//! with Ed25519 and ML-DSA-87 together. The classic types `0x01` and `0x04` keep their own checks (T1-T35). The
//! randomness here is a seeded SplitMix64 and the keys are throw-away test keys.

use azlin_merkle::{InclusionProof, LeafIndex};
use azlin_tlog::{
    max_bundle_bytes, max_note_bytes, max_sig_payload, verify_bundle, Cosigner, Expect, Hash,
    KeyHash, Log, LogKey, MemRecords, MemStore, MemoryKey, Note, NoteError, NoteSig, NoteSigner,
    Origin, Policy, PolicyError, ProofBundle, ReleaseRecord, SigKind, SignError, Span, StrongKey,
    TreeSize, Verified, Verifier, Witness, MAX_RECORD_BYTES, MAX_SIGNATURES, MAX_TEXT_BYTES,
};
use azul_crypto::hash::sha384;
use azul_crypto::limits::Limits;
use azul_crypto::registry::{SUITE_CLASSIC, SUITE_ROOT_1024, SUITE_STRONG_1024};
use azul_crypto::sig::{sig_keygen, sig_public_len, sigset_len, sigset_len_max, SigSet};
use azul_crypto::RngError;
use base64::{engine::general_purpose::STANDARD, Engine};

use crate::common::{hex_string, kname, log_key, record, t, Rng, LOG_KEY_NAME};

/// Test randomness only: a seeded stream, never a real source.
struct Random(Rng);

impl azul_crypto::Rng for Random {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        for chunk in out.chunks_mut(8) {
            let word = self.0.next_u64().to_le_bytes();
            chunk.copy_from_slice(&word[..chunk.len()]);
        }
        Ok(())
    }
}

/// A source that always fails.
struct NoRandom;

impl azul_crypto::Rng for NoRandom {
    fn fill(&mut self, _out: &mut [u8]) -> Result<(), RngError> {
        Err(RngError)
    }
}

const LOG: SigKind = SigKind::StrongLog(SUITE_STRONG_1024);
const COSIGNATURE: SigKind = SigKind::StrongCosignature(SUITE_STRONG_1024);

fn strong(name: &str, seed: u64) -> StrongKey {
    StrongKey::generate(
        kname(name),
        SUITE_STRONG_1024,
        Box::new(Random(Rng::new(seed))),
    )
    .unwrap()
}

fn strong_log() -> StrongKey {
    strong(LOG_KEY_NAME, 1)
}

fn expect(r: &ReleaseRecord) -> Expect {
    Expect {
        kind: r.kind,
        name: r.name.clone(),
        version: r.version.clone(),
        arch: r.arch,
        digest: Some(r.digest),
    }
}

/// A log with one release, signed by `key`.
fn one_release(key: &dyn NoteSigner) -> (Log<MemStore, MemRecords>, Note, ReleaseRecord) {
    let mut log = Log::open(Origin::azlin(), MemStore::new(), MemRecords::new()).unwrap();
    let r = record(0);
    log.append(&r).unwrap();
    let note = log.checkpoint(key, vec![]).unwrap();
    (log, note, r)
}

fn flip(mut bytes: Vec<u8>, at: usize) -> Vec<u8> {
    bytes[at] ^= 0x01;
    bytes
}

/// The note with the payload of its first signature line replaced.
fn with_payload(note: &Note, payload: Vec<u8>) -> Note {
    let line = &note.sigs()[0];
    let sig = NoteSig::new(line.name().clone(), line.key_hash(), payload).unwrap();
    Note::new(note.text().to_string(), vec![sig]).unwrap()
}

#[test]
fn s1_a_strong_checkpoint_signs_and_verifies_and_its_sizes_are_the_suites() {
    let key = strong_log();
    let (_, note, _) = one_release(&key);
    let line = &note.sigs()[0];
    // the signature is the binary signature set of the suite, 4,765 bytes for suite 3
    assert_eq!(line.payload().len(), sigset_len(SUITE_STRONG_1024).unwrap());
    assert_eq!(line.payload().len(), 4765);
    assert_eq!(
        key.public().len(),
        sig_public_len(SUITE_STRONG_1024).unwrap()
    );
    assert_eq!(key.public().len(), 2624);
    assert_eq!(
        line.key_hash(),
        KeyHash::of(&kname(LOG_KEY_NAME), LOG, key.public())
    );
    // the note goes through its text form and verifies
    let parsed = Note::parse(&note.to_bytes()).unwrap();
    assert_eq!(parsed, note);
    assert_eq!(
        parsed.verify(&[key.log_verifier()]),
        Ok(vec![Verified {
            name: kname(LOG_KEY_NAME),
            kind: LOG,
            time: None
        }])
    );
    // the classic key of the same name is another key: its hash does not match this line
    assert_eq!(
        note.verify(&[log_key().verifier(SigKind::Ed25519)]),
        Err(NoteError::NoKnownSignature)
    );
}

#[test]
fn s2_every_limit_follows_the_largest_signature_set() {
    assert_eq!(max_sig_payload(), 8 + sigset_len_max());
    assert!(max_sig_payload() >= 8 + sigset_len(SUITE_STRONG_1024).unwrap());
    assert!(
        max_sig_payload() > 4096,
        "the old flat limit of 4,096 bytes could not hold one strong signature"
    );
    // a note of 16 full-size lines parses, and it fits the limit of a note
    let lines: Vec<NoteSig> = (0..MAX_SIGNATURES)
        .map(|i| {
            NoteSig::new(
                kname(&format!("w{i}.example/k")),
                KeyHash::from_bytes([i as u8; 4]),
                vec![7; max_sig_payload()],
            )
            .unwrap()
        })
        .collect();
    let note = Note::new("x\n".to_string(), lines).unwrap();
    let bytes = note.to_bytes();
    assert!(bytes.len() <= max_note_bytes(), "{}", bytes.len());
    assert_eq!(Note::parse(&bytes), Ok(note.clone()));
    assert!(
        bytes.len() > 64 * 1024,
        "this note is the one a flat 64 KiB refused"
    );
    // one byte more is refused as a line, and a larger note as a note
    assert_eq!(
        NoteSig::new(
            kname("a"),
            KeyHash::from_bytes([0; 4]),
            vec![1; max_sig_payload() + 1]
        ),
        Err(NoteError::TooLarge)
    );
    assert_eq!(
        Note::parse(&vec![b'a'; max_note_bytes() + 1]),
        Err(NoteError::TooLarge)
    );
    assert!(max_note_bytes() > MAX_TEXT_BYTES + MAX_SIGNATURES * max_sig_payload());
    // and the bundle that carries it fits the limit of a bundle
    let bundle = ProofBundle {
        record: vec![b'r'; MAX_RECORD_BYTES],
        proof: InclusionProof {
            index: LeafIndex(0),
            size: TreeSize(1),
            path: vec![Hash::from([3; 32]); 64],
        },
        checkpoint: bytes,
    };
    let text = bundle.to_text().unwrap();
    assert!(text.len() <= max_bundle_bytes());
    assert!(text.len() > 64 * 1024);
    assert_eq!(ProofBundle::parse(text.as_bytes()), Ok(bundle));
}

#[test]
fn s3_a_change_to_the_text_or_to_either_signature_of_the_set_is_refused() {
    let key = strong_log();
    let (_, note, _) = one_release(&key);
    let verifier = key.log_verifier();
    let bad = Err(NoteError::BadSignature {
        name: kname(LOG_KEY_NAME),
    });
    // the text
    let mut text = note.text().to_string().into_bytes();
    text[3] ^= 0x01;
    let changed = Note::new(String::from_utf8(text).unwrap(), note.sigs().to_vec()).unwrap();
    assert_eq!(changed.verify(std::slice::from_ref(&verifier)), bad);
    // each of the two signatures of the set: Ed25519 first, ML-DSA-87 second; both must hold
    let set = SigSet::from_bytes(note.sigs()[0].payload(), &Limits::default()).unwrap();
    assert_eq!(set.records.len(), 2);
    for i in 0..set.records.len() {
        let mut broken = set.clone();
        broken.records[i].bytes = flip(broken.records[i].bytes.clone(), 5);
        let note = with_payload(&note, broken.to_bytes());
        assert_eq!(
            note.verify(std::slice::from_ref(&verifier)),
            bad,
            "record {i}"
        );
    }
    // the untouched set verifies, so the failures above are the changes
    let same = with_payload(&note, set.to_bytes());
    assert!(same.verify(std::slice::from_ref(&verifier)).is_ok());
}

#[test]
fn s4_a_set_with_a_component_less_or_more_or_under_another_suite_is_refused() {
    let key = strong_log();
    let (_, note, _) = one_release(&key);
    let verifier = key.log_verifier();
    let bad = Err(NoteError::BadSignature {
        name: kname(LOG_KEY_NAME),
    });
    let set = SigSet::from_bytes(note.sigs()[0].payload(), &Limits::default()).unwrap();
    // only the Ed25519 signature, which verifies alone: the set is not complete
    let mut one = set.clone();
    one.records.truncate(1);
    assert_eq!(
        with_payload(&note, one.to_bytes()).verify(std::slice::from_ref(&verifier)),
        bad
    );
    // a record more: the limit of a line, which is the longest set of the registry, refuses it
    let mut more = set.clone();
    more.records.push(set.records[0].clone());
    assert_eq!(
        NoteSig::new(
            kname(LOG_KEY_NAME),
            note.sigs()[0].key_hash(),
            more.to_bytes()
        ),
        Err(NoteError::TooLarge)
    );
    // the same records under the header of another suite: never read under the suite of the key
    for suite in [SUITE_CLASSIC, SUITE_ROOT_1024] {
        let mut other = set.clone();
        other.suite = suite;
        assert_eq!(other.to_bytes().len(), set.to_bytes().len());
        assert_eq!(
            with_payload(&note, other.to_bytes()).verify(std::slice::from_ref(&verifier)),
            bad,
            "suite {suite:?}"
        );
    }
    // bytes that are no signature set
    for payload in [
        vec![0u8; 4765],
        vec![1u8],
        note.sigs()[0].payload()[1..].to_vec(),
    ] {
        assert_eq!(
            with_payload(&note, payload).verify(std::slice::from_ref(&verifier)),
            bad
        );
    }
}

#[test]
fn s5_the_key_hash_and_the_verifier_key_carry_the_identifier_of_the_type() {
    let key = strong_log();
    let public = key.public();
    for (kind, tail) in [(LOG, "log"), (COSIGNATURE, "cosignature")] {
        // The key hash of a type of ours: SHA-384(name || 0x0A || 0xFF || identifier || 0x00 || public key)[..4]
        // (before, it was SHA-256; C2SP fixes SHA-256 only for the types 0x01 and 0x04)
        let mut message = LOG_KEY_NAME.as_bytes().to_vec();
        message.push(0x0A);
        message.push(0xFF);
        message.extend_from_slice(format!("azlin.io/signed-note/suite-3/{tail}").as_bytes());
        message.push(0x00);
        message.extend_from_slice(public);
        let digest = sha384(&message);
        let hash = KeyHash::of(&kname(LOG_KEY_NAME), kind, public);
        assert_eq!(hash.as_bytes(), &digest[..4], "{tail}");
        assert_eq!(kind.type_byte(), 0xFF);
        // the verifier key text round trips and holds the key
        let verifier = Verifier {
            name: kname(LOG_KEY_NAME),
            kind,
            public: public.to_vec(),
        };
        let text = verifier.vkey();
        assert_eq!(Verifier::from_vkey(&text), Ok(verifier.clone()));
        let material = STANDARD
            .decode(text.splitn(3, '+').nth(2).unwrap())
            .unwrap();
        assert_eq!(material[0], 0xFF);
        assert_eq!(&material[material.len() - public.len()..], public);
        assert_eq!(hex_string(hash.as_bytes()), text.split('+').nth(1).unwrap());
    }
    // a log type and a cosignature type of one key are two keys, and so are two names
    let log_hash = KeyHash::of(&kname(LOG_KEY_NAME), LOG, public);
    assert_ne!(
        log_hash,
        KeyHash::of(&kname(LOG_KEY_NAME), COSIGNATURE, public)
    );
    assert_ne!(
        log_hash,
        KeyHash::of(&kname("other.example/k"), LOG, public)
    );
}

#[test]
fn s6_a_verifier_key_that_is_not_the_canonical_text_of_a_strong_type_is_refused() {
    let key = strong_log();
    let public = key.public();
    let name = LOG_KEY_NAME;
    let make = |identifier: &str, public: &[u8], type_byte: u8, end: Option<u8>| {
        let mut material = vec![type_byte];
        material.extend_from_slice(identifier.as_bytes());
        if let Some(end) = end {
            material.push(end);
        }
        material.extend_from_slice(public);
        let mut hasher_input = name.as_bytes().to_vec();
        hasher_input.push(0x0A);
        hasher_input.extend_from_slice(&material);
        let digest = sha384(&hasher_input);
        format!(
            "{name}+{}+{}",
            hex_string(&digest[..4]),
            STANDARD.encode(&material)
        )
    };
    let good = "azlin.io/signed-note/suite-3/log";
    // the text with the right hash is a verifier key: the cases below change one thing
    assert!(Verifier::from_vkey(&make(good, public, 0xFF, Some(0))).is_ok());
    let cases: Vec<(&str, String)> = vec![
        (
            "a leading zero",
            make("azlin.io/signed-note/suite-03/log", public, 0xFF, Some(0)),
        ),
        (
            "a plus sign",
            make("azlin.io/signed-note/suite-+3/log", public, 0xFF, Some(0)),
        ),
        (
            "another tail",
            make("azlin.io/signed-note/suite-3/logs", public, 0xFF, Some(0)),
        ),
        (
            "another prefix",
            make("azlin.io/signed-note/suit-3/log", public, 0xFF, Some(0)),
        ),
        ("no zero byte", make(good, public, 0xFF, None)),
        (
            "a suite that is no suite",
            make("azlin.io/signed-note/suite-9/log", public, 0xFF, Some(0)),
        ),
        (
            "a suite of 5 digits",
            make(
                "azlin.io/signed-note/suite-65536/log",
                public,
                0xFF,
                Some(0),
            ),
        ),
        (
            "a key one byte short",
            make(good, &public[..public.len() - 1], 0xFF, Some(0)),
        ),
        (
            "a key one byte long",
            make(good, &[public, &[0][..]].concat(), 0xFF, Some(0)),
        ),
        (
            "an Ed25519 key under a strong type",
            make(good, &public[..32], 0xFF, Some(0)),
        ),
        (
            "a type byte that is none",
            make(good, public, 0x02, Some(0)),
        ),
        (
            "a classic type with a strong key",
            make("", public, 0x01, None),
        ),
    ];
    for (what, text) in cases {
        assert_eq!(
            Verifier::from_vkey(&text),
            Err(NoteError::BadVkey),
            "{what}"
        );
    }
    // the key hash must be the one the name, the type and the key give
    let text = make(good, public, 0xFF, Some(0));
    let parts: Vec<&str> = text.splitn(3, '+').collect();
    let wrong = format!("{}+00000000+{}", parts[0], parts[2]);
    assert_eq!(Verifier::from_vkey(&wrong), Err(NoteError::BadVkey));
    let other = format!("other.example/k{}", &text[name.len()..]);
    assert_eq!(Verifier::from_vkey(&other), Err(NoteError::BadVkey));
    // a text longer than any verifier key is refused before it is decoded
    let long = format!("{name}+00000000+{}", "A".repeat(20_000));
    assert_eq!(Verifier::from_vkey(&long), Err(NoteError::TooLarge));
}

#[test]
fn s7_a_strong_log_and_strong_witnesses_make_a_witnessed_checkpoint() {
    let key = strong_log();
    let w1 = strong("witness.example/w1", 2);
    let w2 = strong("witness.example/w2", 3);
    let witnesses = vec![w1.cosignature_verifier(), w2.cosignature_verifier()];
    let (log, note, r) = one_release(&key);
    let log_vkey = LogKey {
        origin: Origin::azlin(),
        verifier: key.log_verifier(),
    };
    let mut first = Witness::new(Box::new(w1), vec![log_vkey.clone()]).unwrap();
    let mut second = Witness::new(Box::new(w2), vec![log_vkey.clone()]).unwrap();
    let request = log.add_request(TreeSize(0), &note).unwrap();
    let a = first.add_checkpoint(&request, t(1_000)).unwrap();
    let b = second.add_checkpoint(&request, t(1_010)).unwrap();
    // a cosignature is the time and the signature set
    assert_eq!(a.payload().len(), 8 + 4765);
    assert_eq!(&a.payload()[..8], 1_000u64.to_be_bytes());
    assert_eq!(
        a.key_hash(),
        KeyHash::of(
            &kname("witness.example/w1"),
            COSIGNATURE,
            witnesses[0].public.as_slice()
        )
    );
    let cosigned = note.with_sig(a.clone()).unwrap().with_sig(b).unwrap();
    let bundle = log.bundle(LeafIndex(0), &cosigned).unwrap();
    let text = bundle.to_text().unwrap();
    // three strong signature lines: more than three sets of 4,765 bytes, and within the limit of a bundle
    assert!(text.len() > 3 * 4765, "{}", text.len());
    assert!(text.len() <= max_bundle_bytes());
    assert_eq!(ProofBundle::parse(text.as_bytes()), Ok(bundle.clone()));
    let policy = Policy::new(log_vkey.clone(), witnesses.clone(), 2, Span::from_secs(300)).unwrap();
    let logged = verify_bundle(&bundle, &policy, t(2_000), &expect(&r)).unwrap();
    assert_eq!(logged.logged_since(), t(1_010));
    // the time is in the signed message: a changed time is a bad signature
    let mut moved = a.payload().to_vec();
    moved[7] ^= 0x01;
    let forged = NoteSig::new(a.name().clone(), a.key_hash(), moved).unwrap();
    let note_forged = note.with_sig(forged).unwrap();
    let one = Policy::new(log_vkey, witnesses[..1].to_vec(), 1, Span::from_secs(300)).unwrap();
    assert!(matches!(
        one.check(&note_forged, t(2_000)),
        Err(PolicyError::BadSignature { .. })
    ));
}

#[test]
fn s8_the_classic_and_the_strong_types_work_together_in_one_policy() {
    // a classic log with a strong witness and a classic witness
    let classic_log = log_key();
    let strong_witness = strong("witness.example/w1", 2);
    let classic_witness = MemoryKey::from_seed(kname("witness.example/w2"), [11; 32]);
    let log_vkey = LogKey {
        origin: Origin::azlin(),
        verifier: classic_log.verifier(SigKind::Ed25519),
    };
    let verifiers = vec![
        strong_witness.cosignature_verifier(),
        classic_witness.verifier(SigKind::Cosignature),
    ];
    let (log, note, r) = one_release(&classic_log);
    let mut a = Witness::new(Box::new(strong_witness), vec![log_vkey.clone()]).unwrap();
    let mut b = Witness::new(Box::new(classic_witness), vec![log_vkey.clone()]).unwrap();
    let request = log.add_request(TreeSize(0), &note).unwrap();
    let cosigned = note
        .with_sig(a.add_checkpoint(&request, t(1_000)).unwrap())
        .unwrap()
        .with_sig(b.add_checkpoint(&request, t(1_020)).unwrap())
        .unwrap();
    let policy = Policy::new(log_vkey, verifiers, 2, Span::from_secs(300)).unwrap();
    let bundle = log.bundle(LeafIndex(0), &cosigned).unwrap();
    assert_eq!(
        verify_bundle(&bundle, &policy, t(2_000), &expect(&r))
            .unwrap()
            .logged_since(),
        t(1_020)
    );
    // a strong log with classic witnesses
    let log_key_strong = strong_log();
    let w = witness_classic(0);
    let log_vkey = LogKey {
        origin: Origin::azlin(),
        verifier: log_key_strong.log_verifier(),
    };
    let verifiers = vec![w.verifier(SigKind::Cosignature)];
    let (log, note, r) = one_release(&log_key_strong);
    let mut witness = Witness::new(Box::new(w), vec![log_vkey.clone()]).unwrap();
    let request = log.add_request(TreeSize(0), &note).unwrap();
    let cosigned = note
        .with_sig(witness.add_checkpoint(&request, t(1_000)).unwrap())
        .unwrap();
    let policy = Policy::new(log_vkey, verifiers, 1, Span::from_secs(300)).unwrap();
    let bundle = log.bundle(LeafIndex(0), &cosigned).unwrap();
    assert!(verify_bundle(&bundle, &policy, t(2_000), &expect(&r)).is_ok());
    // a signature of the wrong strength does not stand in for a missing one: the log signature of type
    // 0x01 does not satisfy a policy that names the strong log key
    let classic_signed = log.checkpoint(&classic_log, vec![]).unwrap();
    assert_eq!(
        policy.check(&classic_signed, t(2_000)),
        Err(PolicyError::LogNotSigned)
    );
}

fn witness_classic(i: usize) -> MemoryKey {
    crate::common::witness_key(i)
}

#[test]
fn s9_a_cosignature_is_no_log_signature_and_a_log_signature_is_no_cosignature() {
    let key = strong_log();
    let (_, note, _) = one_release(&key);
    // the same key as a cosigner: another key hash, and another domain under the same key
    let cosignature = key.cosign(note.text(), t(5)).unwrap();
    assert_ne!(cosignature.key_hash(), key.log_verifier().key_hash());
    let set_only = cosignature.payload()[8..].to_vec();
    // a relay that gives the cosignature the hash of the log's key: the set does not verify there
    let relabelled =
        NoteSig::new(kname(LOG_KEY_NAME), key.log_verifier().key_hash(), set_only).unwrap();
    let as_log = Note::new(note.text().to_string(), vec![relabelled]).unwrap();
    assert_eq!(
        as_log.verify(&[key.log_verifier()]),
        Err(NoteError::BadSignature {
            name: kname(LOG_KEY_NAME)
        })
    );
    // and the log's signature, with a time put in front, is no cosignature
    let mut payload = 5u64.to_be_bytes().to_vec();
    payload.extend_from_slice(note.sigs()[0].payload());
    let relabelled = NoteSig::new(
        kname(LOG_KEY_NAME),
        key.cosignature_verifier().key_hash(),
        payload,
    )
    .unwrap();
    let as_cosignature = Note::new(note.text().to_string(), vec![relabelled]).unwrap();
    assert_eq!(
        as_cosignature.verify(&[key.cosignature_verifier()]),
        Err(NoteError::BadSignature {
            name: kname(LOG_KEY_NAME)
        })
    );
    // the genuine cosignature verifies and reports its time
    let genuine = Note::new(note.text().to_string(), vec![cosignature]).unwrap();
    assert_eq!(
        genuine.verify(&[key.cosignature_verifier()]),
        Ok(vec![Verified {
            name: kname(LOG_KEY_NAME),
            kind: COSIGNATURE,
            time: Some(t(5))
        }])
    );
    // a text that is no checkpoint is never cosigned
    assert_eq!(
        key.cosign("not a checkpoint\n", t(5)).unwrap_err(),
        SignError::NotACheckpoint
    );
}

#[test]
fn s10_a_note_can_carry_both_signatures_while_a_log_changes_over() {
    let strong_key = strong_log();
    let classic = log_key();
    let (log, note, _) = one_release(&classic);
    let strong_note = log.checkpoint(&strong_key, vec![]).unwrap();
    assert_eq!(strong_note.text(), note.text());
    let both = note.with_sig(strong_note.sigs()[0].clone()).unwrap();
    let classic_v = classic.verifier(SigKind::Ed25519);
    let strong_v = strong_key.log_verifier();
    // each verifier finds its own line; the other is an unknown key to it
    assert_eq!(
        both.verify(std::slice::from_ref(&classic_v)).unwrap().len(),
        1
    );
    assert_eq!(
        both.verify(std::slice::from_ref(&strong_v)).unwrap().len(),
        1
    );
    assert_eq!(
        both.verify(&[classic_v.clone(), strong_v.clone()])
            .unwrap()
            .len(),
        2
    );
    // a bad strong line fails a verifier that knows it and leaves the classic reader alone
    let set = SigSet::from_bytes(strong_note.sigs()[0].payload(), &Limits::default()).unwrap();
    let mut broken = set.clone();
    broken.records[1].bytes = flip(broken.records[1].bytes.clone(), 9);
    let bad_line = NoteSig::new(
        strong_note.sigs()[0].name().clone(),
        strong_note.sigs()[0].key_hash(),
        broken.to_bytes(),
    )
    .unwrap();
    let damaged = note.with_sig(bad_line).unwrap();
    assert!(damaged.verify(std::slice::from_ref(&classic_v)).is_ok());
    assert_eq!(
        damaged.verify(&[classic_v, strong_v]),
        Err(NoteError::BadSignature {
            name: kname(LOG_KEY_NAME)
        })
    );
}

#[test]
fn s11_an_unusable_strong_key_is_refused_when_the_policy_is_built() {
    let key = strong_log();
    let w = strong("witness.example/w1", 2);
    let log = LogKey {
        origin: Origin::azlin(),
        verifier: key.log_verifier(),
    };
    let span = Span::from_secs(60);
    let build = |log: LogKey, witnesses: Vec<Verifier>| Policy::new(log, witnesses, 1, span);
    assert!(build(log.clone(), vec![w.cosignature_verifier()]).is_ok());
    // a bundle of the wrong size
    let mut short = w.cosignature_verifier();
    short.public.pop();
    assert_eq!(
        build(log.clone(), vec![short]).err(),
        Some(PolicyError::BadKey)
    );
    // an Ed25519 component of small order is no key
    let mut weak = w.cosignature_verifier();
    weak.public[..32].fill(0);
    weak.public[0] = 1;
    assert_eq!(
        build(log.clone(), vec![weak]).err(),
        Some(PolicyError::BadKey)
    );
    // a suite for roots only does not sign a note, and a classic suite is not one the policy accepts
    for suite in [SUITE_ROOT_1024, SUITE_CLASSIC] {
        let mut other = w.cosignature_verifier();
        other.kind = SigKind::StrongCosignature(suite);
        assert_eq!(
            build(log.clone(), vec![other]).err(),
            Some(PolicyError::BadKey),
            "{suite:?}"
        );
    }
    // the types: a strong log key is no witness, a strong cosignature key is no log
    let mut wrong = w.cosignature_verifier();
    wrong.kind = LOG;
    assert_eq!(
        build(log.clone(), vec![wrong]).err(),
        Some(PolicyError::WrongKind)
    );
    let mut bad_log = log.clone();
    bad_log.verifier.kind = COSIGNATURE;
    assert_eq!(
        build(bad_log, vec![w.cosignature_verifier()]).err(),
        Some(PolicyError::WrongKind)
    );
    // one key may not vote twice or vote for itself, also when only one component is shared
    let other = strong("witness.example/w2", 3);
    let mut shares_ed25519 = other.cosignature_verifier();
    shares_ed25519.public[..32].copy_from_slice(&w.public()[..32]);
    let two = vec![w.cosignature_verifier(), shares_ed25519];
    assert_eq!(
        build(log.clone(), two).err(),
        Some(PolicyError::DuplicateWitness)
    );
    let mut is_log = other.cosignature_verifier();
    is_log.public[32..].copy_from_slice(&key.public()[32..]);
    assert_eq!(
        build(log.clone(), vec![is_log]).err(),
        Some(PolicyError::WitnessIsLog)
    );
    // across the types: a classic witness with the Ed25519 key of the strong log
    let classic_with_log_key = Verifier {
        name: kname("witness.example/w3"),
        kind: SigKind::Cosignature,
        public: key.public()[..32].to_vec(),
    };
    assert_eq!(
        build(log, vec![classic_with_log_key]).err(),
        Some(PolicyError::WitnessIsLog)
    );
}

#[test]
fn s12_a_strong_key_reports_its_failures_and_keeps_its_secrets() {
    // no randomness: no key and no signature
    assert_eq!(
        StrongKey::generate(kname("a"), SUITE_STRONG_1024, Box::new(NoRandom)).err(),
        Some(SignError::Unavailable)
    );
    let key =
        StrongKey::generate(kname("a"), SUITE_STRONG_1024, Box::new(Random(Rng::new(4)))).unwrap();
    // a suite that may not sign a note is refused before any key is made
    for suite in [SUITE_ROOT_1024, SUITE_CLASSIC] {
        assert_eq!(
            StrongKey::generate(kname("a"), suite, Box::new(Random(Rng::new(4)))).err(),
            Some(SignError::Refused),
            "{suite:?}"
        );
    }
    // keys that were stored come back to the same public key and the same signatures' keys
    let (_, keys) = sig_keygen(SUITE_STRONG_1024, &mut Random(Rng::new(5))).unwrap();
    let stored = keys.to_bytes();
    let secret = hex_string(&stored[..16]);
    let again = azul_crypto::sig::SigningKeys::from_bytes(SUITE_STRONG_1024, &stored).unwrap();
    let restored = StrongKey::from_keys(kname("a"), again, Box::new(Random(Rng::new(6)))).unwrap();
    assert_eq!(restored.public(), keys.verify_keys().to_bytes());
    assert_eq!(restored.suite(), SUITE_STRONG_1024);
    // a signature with a failing source is a signer that cannot be reached, not a panic
    let failing = StrongKey::from_keys(
        kname("a"),
        azul_crypto::sig::SigningKeys::from_bytes(SUITE_STRONG_1024, &stored).unwrap(),
        Box::new(NoRandom),
    )
    .unwrap();
    assert_eq!(failing.sign_text(b"x\n"), Err(SignError::Unavailable));
    // Debug names the key and the suite and nothing else
    for text in [format!("{key:?}"), format!("{restored:?}")] {
        assert!(text.contains("StrongKey"));
        assert!(!text.contains(&secret), "{text}");
        assert!(
            !text.contains(&hex_string(&restored.public()[..8])),
            "{text}"
        );
    }
}
