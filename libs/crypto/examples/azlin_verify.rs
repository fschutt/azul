//! The check of the install scripts: is a file signed by the release key?
//!
//! ```text
//! azlin_verify PUBLIC_KEY_HEX FILE SIGNATURE_FILE
//! ```
//!
//! `PUBLIC_KEY_HEX` is the public key bundle of suite 3 (strong-1024: Ed25519 and ML-DSA-87) as
//! 5,248 hex digits. `FILE` is the manifest and `SIGNATURE_FILE` the signature set that
//! `azlin_sign sign` wrote. Both signatures of the set must be good and the set must be under
//! suite 3. Exit status: 0 verified (one line on stdout), 1 not verified (one line on stderr says
//! why), 2 a bad argument or a file that cannot be read.
//!
//! It reads three inputs, prints one line and contacts nothing. The install scripts download it
//! built static (musl), compare its SHA-256 with the one written in the script, and only then run it.
//! The verification is `azul_crypto::sig::verify`; no primitive is named here.

use std::process::ExitCode;

use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::sig::{verify, SigSet, Verdict, VerifyKeys};
use azul_crypto::Policy;

/// The domain that a signature binds the message to. `azlin_sign` writes the same text.
const DOMAIN: &str = "azlin-install-manifest v1";

/// A manifest is a few lines; a larger file is not one.
const MAX_FILE: u64 = 1 << 20;

/// The signature set of suite 3 is 4,765 bytes; a larger file is not one.
const MAX_SIGNATURE_FILE: u64 = 1 << 16;

fn main() -> ExitCode {
    match run() {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err((code, text)) => {
            eprintln!("azlin_verify: {text}");
            ExitCode::from(code)
        }
    }
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.is_ascii() || text.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    for pair in text.as_bytes().chunks(2) {
        let high = char::from(pair[0]).to_digit(16)?;
        let low = char::from(pair[1]).to_digit(16)?;
        out.push((high * 16 + low) as u8);
    }
    Some(out)
}

/// The exit status and the line for stderr.
type Failure = (u8, String);

fn fail(code: u8, text: String) -> Failure {
    (code, text)
}

fn read_capped(path: &str, max: u64) -> Result<Vec<u8>, Failure> {
    let meta = std::fs::metadata(path).map_err(|e| fail(2, format!("{path}: {e}")))?;
    if meta.len() > max {
        return Err(fail(2, format!("{path}: {} bytes, the limit is {max}", meta.len())));
    }
    std::fs::read(path).map_err(|e| fail(2, format!("{path}: {e}")))
}

fn run() -> Result<String, Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 3 {
        return Err(fail(2, "usage: azlin_verify PUBLIC_KEY_HEX FILE SIGNATURE_FILE".to_string()));
    }
    let public = from_hex(&args[0]).ok_or_else(|| fail(2, "the public key is not hex".to_string()))?;
    let keys = VerifyKeys::from_bytes(SUITE_STRONG_1024, &public)
        .map_err(|e| fail(2, format!("the public key is not a suite 3 bundle: {e:?}")))?;
    let message = read_capped(&args[1], MAX_FILE)?;
    let signature = read_capped(&args[2], MAX_SIGNATURE_FILE)?;
    let policy = Policy::strongest();
    let set = SigSet::from_bytes(&signature, &policy.limits)
        .map_err(|e| fail(1, format!("the signature file is not a signature set: {e:?}")))?;
    if set.suite != SUITE_STRONG_1024 {
        return Err(fail(1, format!("the signature set is under suite {}, the release key is suite 3", set.suite.0)));
    }
    match verify(&policy, &keys, DOMAIN, &message, &set) {
        Verdict::Verified(v) if v.suite == SUITE_STRONG_1024 && v.post_quantum => {
            Ok(format!("verified: suite {}, key {}", v.suite.0, keys.bundle_id().to_hex()))
        }
        Verdict::Verified(_) => Err(fail(1, "the set verified, but not under the post-quantum suite 3".to_string())),
        Verdict::Unverified(failure) => Err(fail(1, format!("not verified: {:?}", failure.reason))),
    }
}
