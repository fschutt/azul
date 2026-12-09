//! The allow-list of `crypto_gate.rs`: where a primitive crate is still named outside `azul-crypto`.
//!
//! One line per file and rule, with the exact count and the ledger row that moves it. The counts
//! only go down. A line that no longer holds fails the gate, so a migrated site must be struck here.

use azul_srcgate::Allow;

pub static ALLOWED: [Allow; 1] = [Allow::file(
    "examples/azul-crypto/",
    "CRYPTO-G1: the crate that wraps the primitives",
)];
