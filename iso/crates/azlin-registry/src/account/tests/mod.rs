//! The acceptance checks of lane W1-S9d for the module `account` of the crate `azlin-registry`: one
//! file per group of checks, each test named `s9d_NN_<what_it_asserts>` after the numbered check of the
//! brief (the checks of the other registry lanes live in their own directories).
//!
//! | file | checks |
//! |---|---|
//! | `lifecycle_tests` | S9D-06 (the unpaid timeline), S9D-08 (the tick), S9D-16 (the derivation's invariants) |
//! | `notices_tests` | what the people of an account hear about it, and that it fits to what they can do |
//! | `entitlement_tests` | S9D-01 to S9D-05, S9D-07, S9D-17, S9D-18 |
//! | `operator_tests` | S9D-10 to S9D-14 |
//! | `held_tests` | an account that holds more than its plan, or that nobody pays for, can still delete |
//! | `invited_tests` | a plan for the first who shows a secret |
//! | `keyrev_tests` | S9D-23 (the operator's key revocation row; coordinator, 2026-11-14) |
//! | `delete_tests` | S9D-15 |
//! | `stolen_key_tests` | what a plan is worth that was signed with a stolen key |
//! | `robust_tests` | S9D-19 (determinism and purity), S9D-20 (a failed read), S9D-21 (the refusals), S9D-22 (events) |
//! | `support` | the doubles of the four seams, the world that commits what an apply returns, the builders |
//!
//! The registry's own hygiene gate (`src/tests/hygiene_tests.rs`, S9A-21) reads the files of this module
//! as it reads every file of the crate.

mod delete_tests;
mod entitlement_tests;
mod held_tests;
mod invited_tests;
mod keyrev_tests;
mod lifecycle_tests;
mod notices_tests;
mod operator_tests;
mod robust_tests;
mod stolen_key_tests;
mod support;
