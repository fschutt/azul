//! Constant-time comparison.

use subtle::ConstantTimeEq;

/// Whether `a` and `b` hold the same bytes. The time depends on the lengths, never on the
/// contents. Use it for every comparison of a MAC, a tag, a token or a key id that is checked
/// against a secret.
#[must_use]
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    bool::from(a.ct_eq(b))
}

#[cfg(test)]
#[path = "ct_test.rs"]
mod ct_test;
