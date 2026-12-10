//! N1-N9: the tree algorithms of a log (CRYPTO-38). A new log has the tree algorithm 2 (SHA-384), its
//! checkpoint names the algorithm, it is signed with both halves of a strong suite and it is witnessed by strong
//! witnesses only. The logs of algorithm 1 keep their bytes (T1-T35 and S1-S12 pin them). The keys are throw-away
//! test keys, and the randomness is a seeded SplitMix64.

use azlin_tlog::{
    max_bundle_bytes, max_note_bytes, max_request_bytes, max_sig_payload, sign_checkpoint,
    verify_bundle, AddRequest, Alarm, BundleError, Checkpoint, CheckpointError, ConsistencyProof,
    Cosigner, Digest, Expect, Field, Hash, InclusionProof, KeyHash, KeyName, LeafIndex, Log,
    LogError, LogKey, MemRecords, MemStore, MemoryKey, Monitor, Note, NoteError, NoteSig,
    NoteSigner, NumberError, Origin, Policy, PolicyError, ProofBundle, ProofError, RecordError,
    RecordStore, ReleaseRecord, RequestError, SigKind, SignError, SignerId, Span, StrongKey,
    TreeAlg, TreeSize, Verifier, Witness, WitnessRefusal, MAX_EXTENSIONS, MAX_PROOF_LINES,
    MAX_RECORD_BYTES, MAX_SIGNATURES,
};
use azul_crypto::compat::{ed25519_from_seed, sha256};
use azul_crypto::hash::sha384;
use azul_crypto::limits::Limits;
use azul_crypto::registry::{SUITE_CLASSIC, SUITE_ROOT_1024, SUITE_STRONG_1024};
use azul_crypto::sig::SigSet;
use azul_crypto::RngError;
use base64::{engine::general_purpose::STANDARD, Engine};

use crate::common::{kname, log_key, record, t, Rng, LOG_KEY_NAME};

/// The tree algorithm of a new log.
const NEW: TreeAlg = TreeAlg::NEW_LOGS;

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

fn strong(name: &str, seed: u64) -> StrongKey {
    StrongKey::generate(
        kname(name),
        SUITE_STRONG_1024,
        Box::new(Random(Rng::new(seed))),
    )
    .unwrap()
}

/// A record of a log of algorithm 2: the digest and the signer id are made with SHA-384.
fn new_record(i: usize) -> ReleaseRecord {
    let mut r = record(i);
    r.digest = Digest::of_alg(NEW, format!("release {i}").as_bytes());
    r.signer = SignerId::of_public_key_with(NEW, &[0x42; 32]);
    r
}

/// A log of algorithm 2 with `n` releases, and the strong key that signs it.
struct Fresh {
    key: StrongKey,
    log: Log<MemStore, MemRecords>,
    vkey: LogKey,
}

fn fresh(n: usize) -> Fresh {
    let key = strong(LOG_KEY_NAME, 1);
    let origin = Origin::azlin();
    let mut log = Log::open_with(NEW, origin.clone(), MemStore::new(), MemRecords::new()).unwrap();
    for i in 0..n {
        log.append(&new_record(i)).unwrap();
    }
    let vkey = LogKey {
        origin,
        verifier: key.log_verifier(),
    };
    Fresh { key, log, vkey }
}

fn span() -> Span {
    Span::from_secs(600)
}

/// The note with the payload of its first signature line replaced.
fn with_payload(note: &Note, payload: Vec<u8>) -> Note {
    let line = &note.sigs()[0];
    let sig = NoteSig::new(line.name().clone(), line.key_hash(), payload).unwrap();
    Note::new(note.text().to_string(), vec![sig]).unwrap()
}

/// The text of a checkpoint made by hand: an origin, a size, a root and the lines after the root.
fn checkpoint_text(size: &str, root: &[u8], lines: &[&str]) -> String {
    let mut out = format!(
        "azlin.io/release-log/v1\n{size}\n{}\n",
        STANDARD.encode(root)
    );
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The same log text signed by a classic Ed25519 key alone (the downgrade a relay or a weak log would try).
fn classic_note(text: &str) -> (Note, MemoryKey) {
    let key = MemoryKey::from_seed(kname(LOG_KEY_NAME), [7; 32]);
    let payload = NoteSigner::sign_text(&key, text.as_bytes()).unwrap();
    let line = NoteSig::new(kname(LOG_KEY_NAME), NoteSigner::key_hash(&key), payload).unwrap();
    (Note::new(text.to_string(), vec![line]).unwrap(), key)
}

#[test]
fn n1_a_new_log_has_algorithm_2_and_its_checkpoint_says_so() {
    let f = fresh(3);
    assert_eq!(f.log.alg(), NEW);
    assert_eq!(NEW, TreeAlg::Sha384);
    assert_eq!(f.log.root().unwrap().as_bytes().len(), 48);
    // a log that is opened the old way has algorithm 1
    let old = Log::open(Origin::azlin(), MemStore::new(), MemRecords::new()).unwrap();
    assert_eq!(old.alg(), TreeAlg::Sha256);
    assert_eq!(old.root().unwrap(), TreeAlg::Sha256.empty_root());
    // the text: the origin, the size, the root of 48 bytes (64 characters), the line of the algorithm
    let note = f.log.checkpoint(&f.key, vec![]).unwrap();
    let lines: Vec<&str> = note.text().lines().collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0], "azlin.io/release-log/v1");
    assert_eq!(lines[1], "3");
    assert_eq!(lines[2].len(), 64);
    assert_eq!(lines[3], "azlin-tree-alg 2");
    let cp = Checkpoint::parse_text(note.text()).unwrap();
    assert_eq!(cp.alg(), TreeAlg::Sha384);
    assert_eq!(cp.root(), f.log.root().unwrap());
    assert_eq!(cp.text(), note.text());
    assert!(cp.extensions().is_empty());
    // an extension of the log stands after the line, and the line is not one of the extensions
    let with = f.log.checkpoint(&f.key, vec!["hello".to_string()]).unwrap();
    assert!(with.text().ends_with("\nazlin-tree-alg 2\nhello\n"));
    let cp = Checkpoint::parse_text(with.text()).unwrap();
    assert_eq!(cp.extensions(), ["hello".to_string()]);
    assert_eq!(cp.text(), with.text());
    // the text of a log of algorithm 1 has no such line
    let cp1 = Checkpoint::new(Origin::azlin(), TreeSize(2), Hash::from([4u8; 32]), vec![]).unwrap();
    assert_eq!(cp1.alg(), TreeAlg::Sha256);
    assert!(!cp1.text().contains("azlin-tree-alg"));
    // the empty tree has the empty root of its own algorithm, and no other
    let empty = Checkpoint::new(Origin::azlin(), TreeSize(0), NEW.empty_root(), vec![]).unwrap();
    assert_eq!(empty.alg(), NEW);
    assert_eq!(Checkpoint::parse_text(&empty.text()), Ok(empty));
    assert_eq!(
        Checkpoint::new(Origin::azlin(), TreeSize(0), Hash::from([0u8; 48]), vec![]),
        Err(CheckpointError::EmptyTreeRoot)
    );
    assert_eq!(
        Checkpoint::new(Origin::azlin(), TreeSize(0), Hash::from([0u8; 32]), vec![]),
        Err(CheckpointError::EmptyTreeRoot)
    );
    // the limit of the extension lines counts the lines of the log only
    let eight: Vec<String> = (0..MAX_EXTENSIONS).map(|i| format!("line {i}")).collect();
    let cp = Checkpoint::new(Origin::azlin(), TreeSize(5), Hash::from([1u8; 48]), eight).unwrap();
    assert_eq!(Checkpoint::parse_text(&cp.text()), Ok(cp));
    let nine: Vec<String> = (0..=MAX_EXTENSIONS).map(|i| format!("line {i}")).collect();
    assert_eq!(
        Checkpoint::new(Origin::azlin(), TreeSize(5), Hash::from([1u8; 48]), nine),
        Err(CheckpointError::TooManyExtensions)
    );
}

#[test]
fn n2_the_line_of_the_tree_algorithm_is_strict() {
    let wide = [1u8; 48];
    let narrow = [1u8; 32];
    let ok = Checkpoint::parse_text(&checkpoint_text("5", &wide, &["azlin-tree-alg 2"])).unwrap();
    assert_eq!(ok.alg(), TreeAlg::Sha384);
    assert_eq!(ok.root().as_bytes(), &wide[..]);
    let refused = |text: String| Checkpoint::parse_text(&text).unwrap_err();
    // the width of the root never names the algorithm
    assert_eq!(
        refused(checkpoint_text("5", &wide, &[])),
        CheckpointError::RootLength,
        "48 bytes and no line"
    );
    assert_eq!(
        refused(checkpoint_text("5", &narrow, &["azlin-tree-alg 2"])),
        CheckpointError::RootLength,
        "32 bytes and the line of algorithm 2"
    );
    // algorithm 1 has no line, so a text has one reading
    assert_eq!(
        refused(checkpoint_text("5", &narrow, &["azlin-tree-alg 1"])),
        CheckpointError::TreeAlgorithmNotCanonical
    );
    // an id that the build does not know is refused as it is, and never guessed
    for id in [0u64, 3, 4, 255, 256, u64::MAX] {
        assert_eq!(
            refused(checkpoint_text(
                "5",
                &wide,
                &[format!("azlin-tree-alg {id}").as_str()]
            )),
            CheckpointError::UnknownTreeAlgorithm(id),
            "id {id}"
        );
    }
    assert_eq!(
        CheckpointError::UnknownTreeAlgorithm(7).to_string(),
        "the tree algorithm 7 is not known to this build"
    );
    // the number is a strict decimal
    for (line, error) in [
        (
            "azlin-tree-alg 02",
            CheckpointError::TreeAlgorithm(NumberError::LeadingZero),
        ),
        (
            "azlin-tree-alg ",
            CheckpointError::TreeAlgorithm(NumberError::NotDecimal),
        ),
        (
            "azlin-tree-alg x",
            CheckpointError::TreeAlgorithm(NumberError::NotDecimal),
        ),
        (
            "azlin-tree-alg -2",
            CheckpointError::TreeAlgorithm(NumberError::NotDecimal),
        ),
        (
            "azlin-tree-alg 99999999999999999999999",
            CheckpointError::TreeAlgorithm(NumberError::Overflow),
        ),
    ] {
        assert_eq!(
            refused(checkpoint_text("5", &wide, &[line])),
            error,
            "{line}"
        );
    }
    // the line stands first among the lines after the root, once, and is no extension of the log
    assert_eq!(
        refused(checkpoint_text("5", &wide, &["one", "azlin-tree-alg 2"])),
        CheckpointError::RootLength,
        "after another line it is an ordinary line, so the root is read as algorithm 1"
    );
    assert_eq!(
        refused(checkpoint_text("5", &narrow, &["one", "azlin-tree-alg 2"])),
        CheckpointError::ReservedExtension
    );
    assert_eq!(
        refused(checkpoint_text(
            "5",
            &wide,
            &["azlin-tree-alg 2", "azlin-tree-alg 2"]
        )),
        CheckpointError::ReservedExtension
    );
    assert_eq!(
        Checkpoint::new(
            Origin::azlin(),
            TreeSize(5),
            Hash::from([1u8; 48]),
            vec!["azlin-tree-alg 2".to_string()]
        ),
        Err(CheckpointError::ReservedExtension)
    );
    // a line that only looks like the reserved text is an ordinary extension line
    for line in [
        "azlin-tree-alg",
        "azlin-tree-algorithm 2",
        "Azlin-tree-alg 2",
    ] {
        let cp = Checkpoint::parse_text(&checkpoint_text("5", &narrow, &[line])).unwrap();
        assert_eq!(cp.extensions(), [line.to_string()]);
        assert_eq!(cp.alg(), TreeAlg::Sha256);
    }
}

/// A signer that signs like a strong key and does not say so: the default of the trait is "not strong".
struct Silent<'a>(&'a StrongKey);

impl NoteSigner for Silent<'_> {
    fn name(&self) -> &KeyName {
        NoteSigner::name(self.0)
    }

    fn key_hash(&self) -> KeyHash {
        NoteSigner::key_hash(self.0)
    }

    fn sign_text(&self, text: &[u8]) -> Result<Vec<u8>, SignError> {
        self.0.sign_text(text)
    }
}

#[test]
fn n3_the_checkpoint_of_a_new_log_is_signed_with_a_strong_key_only() {
    let f = fresh(2);
    assert_eq!(
        f.log.checkpoint(&log_key(), vec![]).err(),
        Some(LogError::Note(NoteError::Sign(SignError::NeedsStrongKey)))
    );
    let cp = Checkpoint::parse_text(f.log.checkpoint(&f.key, vec![]).unwrap().text()).unwrap();
    assert_eq!(
        sign_checkpoint(&cp, &log_key()).err(),
        Some(NoteError::Sign(SignError::NeedsStrongKey))
    );
    // a signer that does not say it is strong is refused as well: the default fails closed
    assert!(!NoteSigner::is_strong(&Silent(&f.key)));
    assert!(NoteSigner::is_strong(&f.key));
    assert!(!NoteSigner::is_strong(&log_key()));
    assert_eq!(
        sign_checkpoint(&cp, &Silent(&f.key)).err(),
        Some(NoteError::Sign(SignError::NeedsStrongKey))
    );
    // the strong key signs, and the line has the whole set of both halves
    let note = sign_checkpoint(&cp, &f.key).unwrap();
    assert_eq!(note.sigs().len(), 1);
    assert_eq!(note.sigs()[0].payload().len(), 4765);
    assert!(note.verify(&[f.key.log_verifier()]).is_ok());
    // a log of algorithm 1 may be signed either way: nothing of before changes
    let one = Checkpoint::new(Origin::azlin(), TreeSize(2), Hash::from([4u8; 32]), vec![]).unwrap();
    assert!(sign_checkpoint(&one, &log_key()).is_ok());
    assert!(sign_checkpoint(&one, &Silent(&f.key)).is_ok());
    assert!(sign_checkpoint(&one, &f.key).is_ok());
    // the cosigner of type 0x04 is C2SP's and does not cosign a tree of algorithm 2, whoever asks
    let witness = MemoryKey::from_seed(kname("witness.example/c1"), [3; 32]);
    assert_eq!(
        Cosigner::cosign(&witness, note.text(), t(10)).err(),
        Some(SignError::NeedsStrongKey)
    );
    assert!(!Cosigner::is_strong(&witness));
    assert!(Cosigner::is_strong(&f.key));
    assert!(Cosigner::cosign(&f.key, note.text(), t(10)).is_ok());
    assert!(Cosigner::cosign(&witness, &one.text(), t(10)).is_ok());
}

#[test]
fn n4_both_signature_halves_are_required_on_the_checkpoint_of_a_new_log() {
    let f = fresh(2);
    let note = f.log.checkpoint(&f.key, vec![]).unwrap();
    let verifier = f.key.log_verifier();
    let one = std::slice::from_ref(&verifier);
    let bad = Err(NoteError::BadSignature {
        name: kname(LOG_KEY_NAME),
    });
    let set = SigSet::from_bytes(note.sigs()[0].payload(), &Limits::default()).unwrap();
    assert_eq!(set.records.len(), 2);
    assert_eq!(set.suite, SUITE_STRONG_1024);
    assert!(with_payload(&note, set.to_bytes()).verify(one).is_ok());
    // strip either half: Ed25519 alone and ML-DSA-87 alone are both refused
    for keep in 0..2 {
        let mut half = set.clone();
        half.records = vec![set.records[keep].clone()];
        assert_eq!(
            with_payload(&note, half.to_bytes()).verify(one),
            bad,
            "only record {keep}"
        );
    }
    // a half twice instead of both: a line may be too long for the limit of a line, and that is a refusal too
    for twice in 0..2 {
        let mut copy = set.clone();
        copy.records = vec![set.records[twice].clone(); 2];
        let line = &note.sigs()[0];
        match NoteSig::new(line.name().clone(), line.key_hash(), copy.to_bytes()) {
            Err(error) => assert_eq!(error, NoteError::TooLarge, "record {twice} twice"),
            Ok(sig) => {
                let note = Note::new(note.text().to_string(), vec![sig]).unwrap();
                assert_eq!(note.verify(one), bad, "record {twice} twice");
            }
        }
    }
    // swap the halves: the same bytes of the same signatures in the other order are no signature either
    let mut swapped = set.clone();
    swapped.records.reverse();
    assert_eq!(swapped.to_bytes().len(), set.to_bytes().len());
    assert_ne!(swapped.to_bytes(), set.to_bytes());
    assert_eq!(with_payload(&note, swapped.to_bytes()).verify(one), bad);
    // the halves under the header of another suite
    for suite in [SUITE_CLASSIC, SUITE_ROOT_1024] {
        let mut other = set.clone();
        other.suite = suite;
        assert_eq!(
            with_payload(&note, other.to_bytes()).verify(one),
            bad,
            "suite {suite:?}"
        );
    }
    // a length that is not the length of the suite: one byte more, one byte less
    let good = set.to_bytes();
    assert!(max_sig_payload() > good.len() + 1);
    let mut longer = good.clone();
    longer.push(0);
    let shorter = good[..good.len() - 1].to_vec();
    for (what, payload) in [("longer", longer), ("shorter", shorter)] {
        assert_eq!(with_payload(&note, payload).verify(one), bad, "{what}");
    }
    // the log key of the policy is checked the same way, for a new log
    let w = strong("witness.example/w1", 2);
    let policy = Policy::new(f.vkey.clone(), vec![w.cosignature_verifier()], 1, span()).unwrap();
    let mut half = set.clone();
    half.records.truncate(1);
    let stripped = with_payload(&note, half.to_bytes());
    assert_eq!(
        policy.check(&stripped, t(10)),
        Err(PolicyError::BadSignature {
            name: kname(LOG_KEY_NAME)
        })
    );
    // a checkpoint of a new log that carries a classic signature alone: the policy of a classic key refuses it
    // as a downgrade, and the policy of the strong key finds no signature of the log
    let (downgraded, key) = classic_note(note.text());
    let classic_policy = Policy::new(
        LogKey {
            origin: Origin::azlin(),
            verifier: key.verifier(SigKind::Ed25519),
        },
        vec![w.cosignature_verifier()],
        1,
        span(),
    )
    .unwrap();
    assert_eq!(
        classic_policy.check(&downgraded, t(10)),
        Err(PolicyError::LogKeyNotStrong)
    );
    assert_eq!(
        policy.check(&downgraded, t(10)),
        Err(PolicyError::LogNotSigned)
    );
}

#[test]
fn n5_a_new_log_is_witnessed_by_our_witnesses_only() {
    let f = fresh(3);
    let note = f.log.checkpoint(&f.key, vec![]).unwrap();
    let request = f.log.add_request(TreeSize(0), &note).unwrap();
    // a witness of type 0x04 cannot follow: the C2SP witnesses cosign SHA-256 trees only
    let classic = MemoryKey::from_seed(kname("witness.example/c1"), [3; 32]);
    let mut weak = Witness::new(Box::new(classic), vec![f.vkey.clone()]).unwrap();
    assert_eq!(
        weak.add_checkpoint(&request, t(1_000)),
        Err(WitnessRefusal::NeedsStrongKey)
    );
    // a strong witness that trusts a classic log key does not cosign it either, though the signature is good
    let (by_classic, key) = classic_note(note.text());
    let classic_log = LogKey {
        origin: Origin::azlin(),
        verifier: key.verifier(SigKind::Ed25519),
    };
    let w1 = strong("witness.example/w1", 2);
    let mut trusting =
        Witness::new(Box::new(strong("witness.example/w1", 2)), vec![classic_log]).unwrap();
    let from_classic = AddRequest::new(TreeSize(0), vec![], by_classic).unwrap();
    assert_eq!(
        trusting.add_checkpoint(&from_classic, t(1_000)),
        Err(WitnessRefusal::NeedsStrongKey)
    );
    // the strong witness cosigns with both halves, and the head it holds names the algorithm
    let mut first = Witness::new(
        Box::new(strong("witness.example/w1", 2)),
        vec![f.vkey.clone()],
    )
    .unwrap();
    let cosignature = first.add_checkpoint(&request, t(1_000)).unwrap();
    assert_eq!(cosignature.payload().len(), 8 + 4765);
    let (size, root) = first.head(&f.vkey.origin).unwrap();
    assert_eq!(size, TreeSize(3));
    assert_eq!(root.alg(), TreeAlg::Sha384);
    // the hash of a log is fixed: another algorithm for the same origin is refused, in both directions
    let one = Checkpoint::new(Origin::azlin(), TreeSize(1), Hash::from([5u8; 32]), vec![]).unwrap();
    let note_one = sign_checkpoint(&one, &f.key).unwrap();
    let switch = AddRequest::new(TreeSize(3), vec![], note_one.clone()).unwrap();
    assert_eq!(
        first.add_checkpoint(&switch, t(1_010)),
        Err(WitnessRefusal::TreeAlgorithmChanged)
    );
    let mut second = Witness::new(
        Box::new(strong("witness.example/w2", 3)),
        vec![f.vkey.clone()],
    )
    .unwrap();
    let start = AddRequest::new(TreeSize(0), vec![], note_one).unwrap();
    assert!(second.add_checkpoint(&start, t(1_000)).is_ok());
    assert_eq!(
        second.head(&f.vkey.origin).unwrap().1.alg(),
        TreeAlg::Sha256
    );
    assert_eq!(
        second.add_checkpoint(&request, t(1_010)),
        Err(WitnessRefusal::TreeAlgorithmChanged)
    );
    // the policy: a strong witness counts, a classic cosignature on a new checkpoint is no vote
    let policy = Policy::new(f.vkey.clone(), vec![w1.cosignature_verifier()], 1, span()).unwrap();
    let cosigned = note.with_sig(cosignature).unwrap();
    assert_eq!(
        policy.check(&cosigned, t(2_000)).unwrap().logged_since(),
        t(1_000)
    );
    // a classic witness whose own code signs the text of the new log: valid under Ed25519, and no vote
    let pair = ed25519_from_seed(&[11; 32]);
    let forged = |text: &str| {
        let message = format!("cosignature/v1\ntime 1000\n{text}");
        let mut payload = 1_000u64.to_be_bytes().to_vec();
        payload.extend_from_slice(&pair.sign(message.as_bytes()));
        let verifier = Verifier {
            name: kname("witness.example/c9"),
            kind: SigKind::Cosignature,
            public: pair.public().to_vec(),
        };
        let line = NoteSig::new(verifier.name.clone(), verifier.key_hash(), payload).unwrap();
        (verifier, line)
    };
    let (verifier, line) = forged(note.text());
    let classic_only = Policy::new(f.vkey.clone(), vec![verifier.clone()], 1, span()).unwrap();
    assert_eq!(
        classic_only.check(&note.with_sig(line.clone()).unwrap(), t(2_000)),
        Err(PolicyError::QuorumNotMet { have: 0, need: 1 })
    );
    let mixed = Policy::new(
        f.vkey.clone(),
        vec![w1.cosignature_verifier(), verifier],
        2,
        span(),
    )
    .unwrap();
    let both = cosigned.with_sig(line).unwrap();
    assert_eq!(
        mixed.check(&both, t(2_000)),
        Err(PolicyError::QuorumNotMet { have: 1, need: 2 })
    );
    // the same classic cosignature does count on a checkpoint of algorithm 1: the rule is about the tree
    let mut old = Log::open(Origin::azlin(), MemStore::new(), MemRecords::new()).unwrap();
    old.append(&record(0)).unwrap();
    let old_note = old.checkpoint(&f.key, vec![]).unwrap();
    let (verifier, line) = forged(old_note.text());
    let old_policy = Policy::new(f.vkey.clone(), vec![verifier], 1, span()).unwrap();
    assert!(old_policy
        .check(&old_note.with_sig(line).unwrap(), t(2_000))
        .is_ok());
}

#[test]
fn n6_requests_and_bundles_carry_hashes_of_48_bytes_and_cap_them() {
    let f = fresh(20);
    let note = f.log.checkpoint(&f.key, vec![]).unwrap();
    // a request with the consistency proof from 4 to 20 leaves: the lines are 64 characters
    let request = f.log.add_request(TreeSize(4), &note).unwrap();
    assert!(!request.proof().is_empty());
    assert!(request
        .proof()
        .iter()
        .all(|hash| hash.as_bytes().len() == 48));
    let bytes = request.to_bytes();
    let lines: Vec<&str> = std::str::from_utf8(&bytes).unwrap().lines().collect();
    assert_eq!(lines[0], "old 4");
    assert!(lines[1..=request.proof().len()]
        .iter()
        .all(|l| l.len() == 64));
    assert_eq!(AddRequest::parse(&bytes), Ok(request.clone()));
    // a line that is no hash of 32 or 48 bytes, or is too long to be one, is refused
    let note_bytes = note.to_bytes();
    let with_line = |line: &str| {
        let mut bytes = format!("old 0\n{line}\n\n").into_bytes();
        bytes.extend_from_slice(&note_bytes);
        bytes
    };
    for (what, line) in [
        ("47 bytes", STANDARD.encode([1u8; 47])),
        ("49 bytes", STANDARD.encode([1u8; 49])),
        ("64 bytes", STANDARD.encode([1u8; 64])),
        ("65 characters", "A".repeat(65)),
    ] {
        assert_eq!(
            AddRequest::parse(&with_line(&line)),
            Err(RequestError::ProofLine),
            "{what}"
        );
    }
    assert_eq!(
        AddRequest::parse(&with_line(&"A".repeat(max_request_bytes()))),
        Err(RequestError::TooLarge)
    );
    // both widths are read as they are
    for width in [32usize, 48] {
        let line = STANDARD.encode(vec![1u8; width]);
        assert!(
            AddRequest::parse(&with_line(&line)).is_ok(),
            "{width} bytes"
        );
    }
    // the most lines, each of 48 bytes, fits the limit of a request, and one more is refused
    let longest = AddRequest::new(
        TreeSize(0),
        vec![Hash::from([1u8; 48]); MAX_PROOF_LINES],
        note.clone(),
    )
    .unwrap();
    assert!(longest.to_bytes().len() <= max_request_bytes());
    assert_eq!(AddRequest::parse(&longest.to_bytes()), Ok(longest));
    assert_eq!(
        AddRequest::new(
            TreeSize(0),
            vec![Hash::from([1u8; 48]); MAX_PROOF_LINES + 1],
            note.clone()
        )
        .err(),
        Some(RequestError::TooMany)
    );
    // a bundle: 64 path hashes of 48 bytes and a record and a note at their limits fit the limit of a bundle
    let sigs: Vec<NoteSig> = (0..MAX_SIGNATURES)
        .map(|i| {
            NoteSig::new(
                kname(&format!("w{i}.example/k")),
                KeyHash::from_bytes([i as u8; 4]),
                vec![7; max_sig_payload()],
            )
            .unwrap()
        })
        .collect();
    let big = Note::new("x\n".to_string(), sigs).unwrap();
    assert!(big.to_bytes().len() <= max_note_bytes());
    let bundle = ProofBundle {
        record: vec![b'r'; MAX_RECORD_BYTES],
        proof: InclusionProof {
            index: LeafIndex(0),
            size: TreeSize(1),
            path: vec![Hash::from([3u8; 48]); 64],
        },
        checkpoint: big.to_bytes(),
    };
    let long = bundle.to_text().unwrap();
    assert!(long.len() <= max_bundle_bytes());
    assert_eq!(ProofBundle::parse(long.as_bytes()), Ok(bundle.clone()));
    let mut too_many = bundle;
    too_many.proof.path.push(Hash::from([3u8; 48]));
    assert_eq!(too_many.to_text(), Err(BundleError::TooManyPath));
}

#[test]
fn n7_a_bundle_of_a_new_log_verifies_and_a_hash_of_another_algorithm_in_it_is_refused() {
    let f = fresh(9);
    let w1 = strong("witness.example/w1", 2);
    let note = f.log.checkpoint(&f.key, vec![]).unwrap();
    let mut witness = Witness::new(
        Box::new(strong("witness.example/w1", 2)),
        vec![f.vkey.clone()],
    )
    .unwrap();
    let request = f.log.add_request(TreeSize(0), &note).unwrap();
    let cosigned = note
        .with_sig(witness.add_checkpoint(&request, t(1_000)).unwrap())
        .unwrap();
    let policy = Policy::new(f.vkey.clone(), vec![w1.cosignature_verifier()], 1, span()).unwrap();
    let r = new_record(5);
    let expect = Expect {
        kind: r.kind,
        name: r.name.clone(),
        version: r.version.clone(),
        arch: r.arch,
        digest: Some(r.digest),
    };
    let bundle = f.log.bundle(LeafIndex(5), &cosigned).unwrap();
    assert!(bundle.proof.path.iter().all(|h| h.as_bytes().len() == 48));
    let text = bundle.to_text().unwrap();
    assert!(text
        .lines()
        .filter(|l| l.starts_with("path="))
        .all(|l| l.len() == 5 + 64));
    assert_eq!(ProofBundle::parse(text.as_bytes()), Ok(bundle.clone()));
    let logged = verify_bundle(&bundle, &policy, t(2_000), &expect).unwrap();
    assert_eq!(logged.checkpoint().alg(), TreeAlg::Sha384);
    assert_eq!(logged.record(), &r);
    // a path hash of 32 bytes in the proof of a log of 48 bytes is a mix, and it is said so
    let mut mixed = bundle.clone();
    mixed.proof.path[0] = Hash::from([9u8; 32]);
    assert_eq!(
        verify_bundle(&mixed, &policy, t(2_000), &expect),
        Err(BundleError::ProofFailed(ProofError::HashAlgorithm))
    );
    // a changed bit in a path hash is a wrong root, as before
    let mut flipped = bundle.clone();
    let mut bytes = flipped.proof.path[1].as_bytes().to_vec();
    bytes[0] ^= 1;
    flipped.proof.path[1] = Hash::new(TreeAlg::Sha384, &bytes).unwrap();
    assert_eq!(
        verify_bundle(&flipped, &policy, t(2_000), &expect),
        Err(BundleError::ProofFailed(ProofError::RootMismatch))
    );
    // a checkpoint of a tree algorithm that the build does not know is refused as such
    let text = format!(
        "azlin.io/release-log/v1\n9\n{}\nazlin-tree-alg 7\n",
        STANDARD.encode([1u8; 48])
    );
    let (unknown, _) = classic_note(&text);
    let wrong = ProofBundle {
        record: bundle.record.clone(),
        proof: bundle.proof.clone(),
        checkpoint: unknown.to_bytes(),
    };
    assert_eq!(
        verify_bundle(&wrong, &policy, t(2_000), &expect),
        Err(BundleError::Checkpoint(
            CheckpointError::UnknownTreeAlgorithm(7)
        ))
    );
    let policy_error = policy.check(&unknown, t(2_000)).unwrap_err();
    assert_eq!(
        policy_error,
        PolicyError::Checkpoint(CheckpointError::UnknownTreeAlgorithm(7))
    );
}

#[test]
fn n8_records_and_digests_follow_the_tree_of_the_log() {
    // the digest names its algorithm in the record, and the old form still reads
    let wide = Digest::of_alg(NEW, b"signed manifest bytes");
    assert_eq!(wide.alg(), TreeAlg::Sha384);
    assert_eq!(wide.as_bytes().len(), 48);
    let shown = wide.to_string();
    assert!(shown.starts_with("sha384:"));
    assert_eq!(shown.len(), 7 + 96);
    assert_eq!(Digest::from_text(&shown), Ok(wide));
    let narrow = Digest::of(b"signed manifest bytes");
    assert_eq!(narrow.alg(), TreeAlg::Sha256);
    assert!(narrow.to_string().starts_with("sha256:"));
    assert_eq!(narrow.to_string().len(), 7 + 64);
    assert_eq!(Digest::from_text(&narrow.to_string()), Ok(narrow));
    assert_ne!(narrow, wide);
    assert_eq!(
        Some(Digest::from_bytes([1u8; 32])),
        Digest::from_slice(TreeAlg::Sha256, &[1u8; 32])
    );
    assert_eq!(Digest::from_slice(TreeAlg::Sha384, &[1u8; 32]), None);
    // the digest text: the width of the algorithm, lower-case hex, nothing else
    let bad = Err(RecordError::Value(Field::Digest));
    let hex48 = "ab".repeat(48);
    let hex32 = "ab".repeat(32);
    assert!(Digest::from_text(&format!("sha384:{hex48}")).is_ok());
    for text in [
        format!("sha384:{hex32}"),
        format!("sha256:{hex48}"),
        format!("sha384:{}", hex48.to_uppercase()),
        format!("sha384:{}", &hex48[..94]),
        format!("sha384:{hex48}00"),
        format!("sha512:{hex48}"),
        format!("SHA384:{hex48}"),
        hex48.clone(),
        "sha384:".to_string(),
    ] {
        assert_eq!(Digest::from_text(&text), bad, "{text}");
    }
    // a record of a new log is the same record with a digest of 48 bytes
    let r = new_record(2);
    assert_eq!(r.digest.alg(), TreeAlg::Sha384);
    let bytes = r.to_bytes();
    assert!(std::str::from_utf8(&bytes)
        .unwrap()
        .contains("\ndigest=sha384:"));
    assert_eq!(ReleaseRecord::parse(&bytes), Ok(r.clone()));
    assert_eq!(r.leaf_hash(), TreeAlg::Sha384.leaf_hash(&bytes));
    assert_eq!(
        record(2).leaf_hash(),
        TreeAlg::Sha256.leaf_hash(&record(2).to_bytes())
    );
    // the signer id of a new log is the start of a SHA-384, the old one the start of a SHA-256
    let new_id = SignerId::of_public_key_with(NEW, &[0x42; 32]);
    let old_id = SignerId::of_public_key(&[0x42; 32]);
    assert_eq!(
        old_id,
        SignerId::of_public_key_with(TreeAlg::Sha256, &[0x42; 32])
    );
    let wide_key_id = sha384(&[0x42; 32]);
    let narrow_key_id = sha256(&[0x42; 32]);
    assert_eq!(&new_id.as_bytes()[..], &wide_key_id[..8]);
    assert_eq!(&old_id.as_bytes()[..], &narrow_key_id[..8]);
    assert_ne!(new_id, old_id);
    // a log refuses a digest of another algorithm and appends nothing
    let mut new_log = fresh(1).log;
    assert_eq!(
        new_log.append(&record(1)),
        Err(LogError::DigestAlgorithm {
            index: LeafIndex(1)
        })
    );
    assert_eq!(new_log.size(), TreeSize(1));
    let mut old_log = Log::open(Origin::azlin(), MemStore::new(), MemRecords::new()).unwrap();
    assert_eq!(
        old_log.append(&new_record(0)),
        Err(LogError::DigestAlgorithm {
            index: LeafIndex(0)
        })
    );
    assert_eq!(old_log.size(), TreeSize(0));
    // the algorithm is never taken from the stores: a log of 48 bytes does not open as a log of 32
    let (store, records) = fresh(3).log.into_parts();
    let wrong = Log::open(Origin::azlin(), store.clone(), records.clone());
    assert_eq!(
        wrong.err(),
        Some(LogError::DigestAlgorithm {
            index: LeafIndex(0)
        })
    );
    let again = Log::open_with(NEW, Origin::azlin(), store, records).unwrap();
    assert_eq!(again.size(), TreeSize(3));
    assert_eq!(again.alg(), NEW);
    // a store whose leaves are of the other algorithm is refused too
    let leaves = MemStore::from_leaves(vec![TreeAlg::Sha256.leaf_hash(&new_record(0).to_bytes())]);
    let mut stored = MemRecords::new();
    RecordStore::append(&mut stored, new_record(0).to_bytes()).unwrap();
    assert_eq!(
        Log::open_with(NEW, Origin::azlin(), leaves, stored).err(),
        Some(LogError::RecordMismatch {
            index: LeafIndex(0)
        })
    );
}

#[test]
fn n9_a_monitor_follows_a_new_log_and_sees_a_change_of_the_algorithm() {
    let mut f = fresh(4);
    let w1 = strong("witness.example/w1", 2);
    let mut witness = Witness::new(
        Box::new(strong("witness.example/w1", 2)),
        vec![f.vkey.clone()],
    )
    .unwrap();
    let policy = Policy::new(f.vkey.clone(), vec![w1.cosignature_verifier()], 1, span()).unwrap();
    let note = f.log.checkpoint(&f.key, vec![]).unwrap();
    let request = f.log.add_request(TreeSize(0), &note).unwrap();
    let cosigned = note
        .with_sig(witness.add_checkpoint(&request, t(1_000)).unwrap())
        .unwrap();
    let mut monitor = Monitor::new(policy);
    assert!(monitor.observe(&cosigned, t(2_000), None).is_ok());
    assert_eq!(monitor.checkpoint().unwrap().alg(), TreeAlg::Sha384);
    // the records of the whole tree hash to the root of 48 bytes, and the monitor knows the digests
    let records: Vec<Vec<u8>> = (0..4).map(|i| new_record(i).to_bytes()).collect();
    assert_eq!(monitor.ingest(&records), Ok(()));
    assert_eq!(monitor.knows(&new_record(2).digest), Some(&new_record(2)));
    assert_eq!(monitor.knows(&Digest::of(b"release 2")), None);
    let mut damaged = records.clone();
    damaged[1] = new_record(9).to_bytes();
    assert_eq!(monitor.ingest(&damaged), Err(Alarm::RecordsMismatch));
    // a checkpoint of algorithm 1 for the same log, validly signed and cosigned, raises the alarm
    let one = Checkpoint::new(Origin::azlin(), TreeSize(1), Hash::from([5u8; 32]), vec![]).unwrap();
    let note_one = sign_checkpoint(&one, &f.key).unwrap();
    let mut second = Witness::new(
        Box::new(strong("witness.example/w1", 2)),
        vec![f.vkey.clone()],
    )
    .unwrap();
    let start = AddRequest::new(TreeSize(0), vec![], note_one.clone()).unwrap();
    let cosigned_one = note_one
        .with_sig(second.add_checkpoint(&start, t(1_100)).unwrap())
        .unwrap();
    assert_eq!(
        monitor.observe(&cosigned_one, t(2_000), None),
        Err(Alarm::TreeAlgorithmChanged)
    );
    // the log grows and the monitor follows with a consistency proof of 48-byte hashes
    f.log.append(&new_record(4)).unwrap();
    let grown = f.log.checkpoint(&f.key, vec![]).unwrap();
    let request = f.log.add_request(TreeSize(4), &grown).unwrap();
    let cosigned = grown
        .with_sig(witness.add_checkpoint(&request, t(1_200)).unwrap())
        .unwrap();
    let proof = ConsistencyProof {
        old: TreeSize(4),
        new: TreeSize(5),
        path: request.proof().to_vec(),
    };
    assert!(monitor.observe(&cosigned, t(2_000), Some(&proof)).is_ok());
    assert_eq!(monitor.checkpoint().unwrap().size(), TreeSize(5));
}
