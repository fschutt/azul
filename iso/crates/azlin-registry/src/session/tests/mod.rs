//! The acceptance checks of lane W1-S9b for `session/` of the crate `azlin-registry`: one file per
//! group of checks, each test named `s9b_NN_<what_it_asserts>` after the numbered check of the brief
//! (a check with a mutant round is tagged [M]; the replayable patches are in `iso/mutants/`).
//!
//! | file | checks |
//! |---|---|
//! | `token_tests` | S9B-17 (the strict reader, the one hash, the render) and the token's secrecy |
//! | `refusal_tests` | S9B-20 (the refusal table) |
//! | `expiry_tests` | S9B-07 (the pure parts: `family_expires_at`, the lapse rule), the credential lifetime |
//! | `refresh_tests` | S9B-01 to -13, -18, -21 to -25: the refresh with a token, and its property model |
//! | `key_tests` | S9B-14 (the device key), S9B-15 (app principals) |
//! | `prepare_tests` | S9B-16 (the leader's draws, the witnesses), the refresh end to end |
//! | `sweep_tests` | S9B-19 (the tick's sweep), S9B-08 (the sweep's part) |
//! | `golden_tests` | S9B-26 (the credential's facts against azlin-creds' claims) |

mod expiry_tests;
mod golden_tests;
mod key_tests;
mod prepare_tests;
mod refresh_tests;
mod refusal_tests;
mod support;
mod sweep_tests;
mod token_tests;
