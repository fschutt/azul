//! The acceptance checks of lane W1-S9f for the module `keys` of the crate `azlin-registry`: each test is
//! named `s9f_NN_<what_it_asserts>` after the numbered check of the brief, or after the rule it is about.
//!
//! | file | checks |
//! |---|---|
//! | `custody_tests` | S9F-01 to S9F-03 and the locks of a new key: its number, its proof, its public key |
//! | `life_tests` | S9F-04, S9F-05, S9F-08, S9F-11 |
//! | `rotation_tests` | S9F-06, S9F-07, S9F-09, S9F-10, S9F-13 |
//! | `holder_tests` | S9F-12, S9F-14: opening a sealed copy, and that no secret is in the state |
//! | `restore_tests` | `an_older_key_does_not_sign_again_after_a_restore` and the pins |
//! | `standing_tests` | a certificate made outside the registry opens nothing |
//! | `robust_tests` | S9F-15, S9F-16, the refusals, the number of rows |
//! | `support` | a group of voters with real keys, whose leader does what the plan says |
//!
//! `src/keys/mutants/*.patch` turn one lock off each, and name the test that has to be red then. Each can be
//! replayed with `iso/scripts/mutants.sh --patch FILE`.

mod custody_tests;
mod holder_tests;
mod life_tests;
mod restore_tests;
mod robust_tests;
mod rotation_tests;
mod standing_tests;
mod support;
