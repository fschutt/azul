//! owned by lane W1-S13b1
//!
//! Store purchases for the payments service: App Store Server Notifications V2 and Google Play real-time notifications verified and mapped to neutral events.
//! (planning/architecture.md 2.4; iso/docs/PRICES.md 15; build unit S13, lanes W1-S13b1, S13b2).
//!
//! This lib.rs is the scaffold's and final: the lanes fill the module files, never this one.

#![forbid(unsafe_code)]

pub mod apple;
pub mod core;
pub mod google;
