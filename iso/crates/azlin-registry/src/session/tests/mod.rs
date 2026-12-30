//! The acceptance checks of lane W1-S9b for `session/` of the crate `azlin-registry`: one file per
//! group of checks, each test named `s9b_NN_<what_it_asserts>` after the numbered check of the brief
//! (a check with a mutant round is tagged [M]; the replayable patches are in `iso/mutants/`).
//!
//! | file | checks |
//! |---|---|
//! | `refusal_tests` | S9B-20 (the refusal table) |
//! | `expiry_tests` | the credential lifetime |
//! | `last_tests` | the credential that a question names: a lost answer, a copied key |
//! | `refresh_tests` | the refresh of a device: the signature, the standing checks, the grant, the person's devices |
//! | `key_tests` | S9B-14 (what a signature must cover), S9B-15 (app principals) |
//! | `rules_tests` | the rules of the groups of a person, over a real team log |
//! | `recovery_tests` | somebody with the code from his paper, or with two contacts |
//! | `ways_tests` | which paper counts, over a real team log |
//! | `prepare_tests` | S9B-16 (the leader's draw), the refresh end to end |
//! | `golden_tests` | S9B-26 (the credential's facts against azlin-creds' claims) |

mod expiry_tests;
mod golden_tests;
mod key_tests;
mod last_tests;
mod prepare_tests;
mod recovery_tests;
mod refresh_tests;
mod refusal_tests;
mod rules_tests;
mod support;
mod ways_tests;
