//! Writes a set of test values for the Node benchmark (`bench.mjs`): a key bundle of suite 3, a
//! message, and the signature set over it, in hex. The keys are throw-away. Run it as
//! `cargo run --release -p azlin-room-wasm --example vector -- <file>`.

use std::fmt::Write as _;

use azul_crypto::compat::ed25519_from_seed;
use azul_crypto::policy::Policy;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::rng::OsRng;
use azul_crypto::sig::{sig_keygen, sign};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: vector <file>");
        std::process::exit(2);
    };
    let (verify, keys) = sig_keygen(SUITE_STRONG_1024, &mut OsRng).expect("keys");
    let domain = "azmeet/v2/proof";
    let message = format!("{domain}\nroom\ndevice\nkem\nsig_pk");
    let set = sign(&Policy::strongest(), &keys, domain, message.as_bytes(), &mut OsRng).expect("set");
    // A plain Ed25519 signature, for the Web Crypto comparison.
    let ed = ed25519_from_seed(&[7u8; 32]);
    let ed_message = b"a plain Ed25519 message";
    let mut out = String::new();
    let _ = writeln!(out, "keys={}", hex(&verify.to_bytes()));
    let _ = writeln!(out, "domain={}", hex(domain.as_bytes()));
    let _ = writeln!(out, "message={}", hex(message.as_bytes()));
    let _ = writeln!(out, "set={}", hex(&set.to_bytes()));
    let _ = writeln!(out, "ed_public={}", hex(&ed.public()));
    let _ = writeln!(out, "ed_message={}", hex(ed_message));
    let _ = writeln!(out, "ed_signature={}", hex(&ed.sign(ed_message)));
    std::fs::write(&path, out).expect("write the vector");
}
