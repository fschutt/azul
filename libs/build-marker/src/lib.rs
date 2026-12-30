//! Marks a build that is for tests only.
//!
//! Some cargo features weaken a check: with `acme-test-roots` a server trusts the certificates of a test bed, with `test-hooks` a variable answers for
//! the person. A program with such a feature must never reach anybody. So it carries a text that says what it is:
//!
//! ```text
//! AZLIN-BUILD-MARKER:acme-test-roots:it-trusts-the-roots-of-a-test-bed
//! ```
//!
//! `scripts/check_no_test_hooks.py` looks for these texts, and everything that packs, signs or uploads a program asks it.
//!
//! A crate gives the mark like this. The macro is only there with the feature, because the feature brings this crate:
//!
//! ```toml
//! [features]
//! acme-test-roots = ["dep:azlin-build-marker"]
//!
//! [dependencies]
//! azlin-build-marker = { path = "../build-marker", optional = true }
//! ```
//!
//! ```
//! // both stand behind `#[cfg(feature = "acme-test-roots")]`
//! fn trusts_a_test_bed() -> bool {
//!     azlin_build_marker::weakened!("acme-test-roots", "it-trusts-the-roots-of-a-test-bed");
//!     true
//! }
//! # assert!(trusts_a_test_bed());
//! ```
//!
//! `scripts/ci/features_gate.py` knows every feature of every crate, and it is red when one that weakens a check gives no mark.
#![no_std]
#![forbid(unsafe_code)]

/// Puts the mark of a feature into the program. It is a statement, and it belongs into the function that does what a shipped program never does: wherever
/// that function is, the mark is too.
#[macro_export]
macro_rules! weakened {
    ($feature:literal, $what:literal) => {{
        #[used]
        static MARKER: &str = concat!("AZLIN-BUILD-MARKER:", $feature, ":", $what);
        // a linker drops a text that no code reads
        // drop: the call itself is the reading, and the text comes back unchanged
        let _ = ::core::hint::black_box(MARKER);
    }};
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
