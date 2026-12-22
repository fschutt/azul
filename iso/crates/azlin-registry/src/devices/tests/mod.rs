//! The acceptance checks of lane W1-S9c for the module `devices` of azlin-registry: one file per group
//! of checks, each test named `s9c_NN_<what_it_asserts>` after the numbered check of the brief (the
//! checks of the other registry lanes live in their own directories).
//!
//! | file | checks |
//! |---|---|
//! | `enroll_tests` | S9C-01, -02, -04, -05, -06, -07: begin, approve, cancel |
//! | `hold_tests` | S9C-03, -08, -21: `wraps_releasable`, the sweep of holds and of begins nobody approved |
//! | `finish_tests` | S9C-09: the first token family |
//! | `lockdown_tests` | S9C-10, -11, -12: "lock down from this device" |
//! | `revoke_tests` | S9C-13 to -17: removal, a member's removal, a credential nonce, wipe, push and p2p |
//! | `events_tests` | S9C-18, -22: events and audiences, no address and no free text |
//! | `plumbing_tests` | S9C-19, -20, -24: determinism, store failures, the refusal table |
//! | `matrix_tests` | S9C-25: the E2 matrix |
//! | `audit_tests` | S9C-23: the old properties, carried or gone on purpose |

// the checks commit many `Applied` whose reply they do not read
#![allow(unused_must_use)]

mod audit_tests;
mod enroll_tests;
mod events_tests;
mod finish_tests;
mod hold_tests;
mod lockdown_tests;
mod matrix_tests;
mod plumbing_tests;
mod revoke_tests;
mod support;
