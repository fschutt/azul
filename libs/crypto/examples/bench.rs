//! Times the operations of every suite of azlin-crypto and prints one JSON line per measurement.
//!
//! Run it in release mode, on the device whose numbers are wanted:
//!
//! ```text
//! cargo run --release -p azlin-crypto --example bench             # the full run
//! cargo run --release -p azlin-crypto --example bench -- --quick  # a few iterations each
//! ```
//!
//! Each line has the operation, the suite, the iteration count, the median, the smallest and the
//! largest time in milliseconds, and the size of the result in bytes where there is one. The first
//! line names the machine (operating system, architecture) so a file of lines can be read later.
//! The bench uses only the public API: what a caller pays is what is measured. Random bytes come
//! from the operating system. Nothing is written anywhere.

use std::time::Instant;

use azul_crypto::aead::{aead_open, aead_seal, AeadAlg};
use azul_crypto::hash::{hash, sha384, HashAlg};
use azul_crypto::kem::kem_keygen;
use azul_crypto::pwhash::{password_hash, COST_PHONE};
use azul_crypto::registry::{SUITE_DROP, SUITE_HYBRID_768, SUITE_ROOT_1024, SUITE_STRONG_1024};
use azul_crypto::rng::OsRng;
use azul_crypto::seal::{open, seal_to};
use azul_crypto::sig::{sig_keygen, sign, verify};
use azul_crypto::{CryptoError, Policy, SuiteId};

/// A fixed point in time for the policy (2027-01-15), so the policy does not depend on the clock of
/// the device under test.
const NOW: u64 = 1_800_000_000;

/// The size of the message that is sealed and signed: a small record, as the apps use them.
const MESSAGE_LEN: usize = 1024;

/// The size of the buffer for the AEAD and the hash: one megabyte.
const BULK_LEN: usize = 1 << 20;

fn policy_for(suite: SuiteId) -> Policy {
    let mut policy = Policy::strongest().at(NOW);
    if suite == SUITE_HYBRID_768 {
        policy.min_strength = 2;
        policy = policy.with_accepted(SUITE_HYBRID_768);
    }
    policy
}

fn millis(seconds: f64) -> f64 {
    seconds * 1000.0
}

/// One measurement: `run` is called once to warm up, then `iterations` times.
fn measure<T>(
    name: &str,
    suite: Option<u16>,
    iterations: u32,
    mut run: impl FnMut() -> Result<T, CryptoError>,
    size: impl Fn(&T) -> Option<usize>,
) {
    let suite_text = suite.map_or_else(|| "null".to_string(), |s| s.to_string());
    let first = match run() {
        Ok(value) => value,
        Err(error) => {
            let message = format!("{error:?}").replace('"', "'");
            println!(
                "{{\"op\":\"{name}\",\"suite\":{suite_text},\"error\":\"{message}\"}}"
            );
            return;
        }
    };
    let bytes = size(&first);
    let mut times = Vec::with_capacity(iterations as usize);
    for _ in 0..iterations {
        let start = Instant::now();
        let result = run();
        let elapsed = start.elapsed().as_secs_f64();
        if result.is_err() {
            println!("{{\"op\":\"{name}\",\"suite\":{suite_text},\"error\":\"a later run failed\"}}");
            return;
        }
        times.push(elapsed);
    }
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    let bytes_text = bytes.map_or_else(|| "null".to_string(), |b| b.to_string());
    println!(
        "{{\"op\":\"{name}\",\"suite\":{suite_text},\"n\":{iterations},\"median_ms\":{:.3},\"min_ms\":{:.3},\"max_ms\":{:.3},\"bytes\":{bytes_text}}}",
        millis(median),
        millis(times[0]),
        millis(times[times.len() - 1]),
    );
}

fn main() {
    let quick = std::env::args().any(|a| a == "--quick");
    // Post-quantum signing is slow on a phone: fewer runs of what costs more.
    let fast = if quick { 3 } else { 50 };
    let slow = if quick { 1 } else { 5 };
    println!(
        "{{\"machine\":{{\"os\":\"{}\",\"arch\":\"{}\",\"quick\":{quick}}}}}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );

    let mut rng = OsRng;
    let message = vec![0x5a_u8; MESSAGE_LEN];

    for suite in [SUITE_HYBRID_768, SUITE_STRONG_1024, SUITE_ROOT_1024, SUITE_DROP] {
        let id = Some(suite.0);
        let policy = policy_for(suite);

        measure(
            "kem_keygen",
            id,
            slow,
            || kem_keygen(suite, &mut OsRng),
            |(public, _)| Some(public.bytes.len()),
        );
        let Ok((public, secret)) = kem_keygen(suite, &mut rng) else {
            continue;
        };
        measure(
            "seal_to",
            id,
            fast,
            || seal_to(&policy, &public, b"bench", &message, &mut OsRng),
            |envelope| Some(envelope.len()),
        );
        if let Ok(envelope) = seal_to(&policy, &public, b"bench", &message, &mut rng) {
            measure(
                "open",
                id,
                fast,
                || open(&policy, &secret, b"bench", &envelope),
                |plain| Some(plain.len()),
            );
        }
    }

    for suite in [SUITE_STRONG_1024, SUITE_ROOT_1024] {
        let id = Some(suite.0);
        let policy = Policy::strongest().at(NOW);
        measure(
            "sig_keygen",
            id,
            slow,
            || sig_keygen(suite, &mut OsRng),
            |(verify_keys, _)| Some(verify_keys.to_bytes().len()),
        );
        let Ok((verify_keys, signing_keys)) = sig_keygen(suite, &mut rng) else {
            continue;
        };
        measure(
            "sign",
            id,
            slow,
            || sign(&policy, &signing_keys, "azul/bench v1", &message, &mut OsRng),
            |set| Some(set.to_bytes().len()),
        );
        if let Ok(set) = sign(&policy, &signing_keys, "azul/bench v1", &message, &mut rng) {
            measure(
                "verify",
                id,
                slow,
                || {
                    let verdict = verify(&policy, &verify_keys, "azul/bench v1", &message, &set);
                    if verdict.is_verified() {
                        Ok(())
                    } else {
                        Err(CryptoError::Malformed("the bench signature did not verify"))
                    }
                },
                |()| None,
            );
        }
    }

    let bulk = vec![0xa5_u8; BULK_LEN];
    let key = [7_u8; 32];
    let limits = Policy::strongest().limits;
    measure(
        "aead_seal_1MiB",
        None,
        fast,
        || aead_seal(AeadAlg::XChaCha20Poly1305, &key, b"bench", &bulk, &limits, &mut OsRng),
        |blob| Some(blob.len()),
    );
    if let Ok(blob) = aead_seal(AeadAlg::XChaCha20Poly1305, &key, b"bench", &bulk, &limits, &mut rng) {
        measure(
            "aead_open_1MiB",
            None,
            fast,
            || aead_open(AeadAlg::XChaCha20Poly1305, &key, b"bench", &blob, &limits),
            |plain| Some(plain.len()),
        );
    }
    measure(
        "sha384_1MiB",
        None,
        fast,
        || Ok(sha384(&bulk)),
        |digest| Some(digest.len()),
    );
    measure(
        "blake3_1MiB",
        None,
        fast,
        || Ok(hash(HashAlg::Blake3, &bulk)),
        |_| Some(32),
    );

    // The password hash at the cost of a phone-class device: 512 MiB, 3 passes, 4 lanes. It
    // allocates the memory, so a small phone may refuse: the line then says an error.
    let policy = Policy::strongest().at(NOW);
    measure(
        "password_hash_phone_cost",
        None,
        if quick { 1 } else { 3 },
        || password_hash(&policy, b"bench password", &[3_u8; 16], &COST_PHONE),
        |secret| Some(secret.expose().len()),
    );
}
