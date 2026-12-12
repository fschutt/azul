//! azlin-erp-glue: AzERP's business functions, plain Rust, tested without a window.
//!
//! - [`ctx`]: the context a tool runs in (the database, the clock, the id source, the session, the
//!   outbox, the PDF output), the registry of tools by name, and the error of a tool (design
//!   section 14.3);
//! - [`ledger`]: posting and reversing a journal entry, the trial balance and the invariants;
//! - [`ops`]: the sales, procurement, inventory, returns, hr and project tools;
//! - [`services`]: the mail, PDF, documents, auth, notification, numbering, health and search tools;
//! - [`testkit`]: a fixed clock, a counter of ids and an outbox that is a `Vec`, for tests.
//!
//! Lane L0 wrote the skeleton and the signatures. A function that a later lane fills returns a
//! `NotBuilt` error until then, and its doc comment says which lane (`lane L3a`).
//!
//! Who edits what (design section 14.7). Each lane has its own folder and its own `register`
//! function, so no two lanes edit one file:
//!
//! | Files | Lane |
//! |---|---|
//! | `ledger/**`: accounting, ap, ar, assets, banking and the posting core | L3a |
//! | `ops/**`: sales, procurement, inventory, returns, hr, pm | L3b |
//! | `services/**`: mail, pdf, documents, auth, notification, numbering, health, search | L3c |
//! | `tests/rules_*.rs` | L5 |
//! | `Cargo.toml`, `lib.rs`, `ctx.rs`, `testkit.rs`, `api_pin_test.rs` | L0, then main |
//!
//! A signature the design names does not change on a lane's own say: `api_pin_test.rs` fails when
//! it does.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

pub mod ctx;
pub mod ledger;
pub mod ops;
pub mod services;
pub mod testkit;

pub use ctx::{
    register_all, AttachmentDto, Clock, Ctx, DocumentDto, IdSource, Outbox, OutgoingMailDto, PdfOut, Session, ToolError,
    ToolFn, ToolRegistry,
};
pub use ledger::{
    check_invariants, post_journal_entry, reverse_journal_entry, trial_balance, PostError, PostedEntry, TrialRow,
};

#[cfg(test)]
mod api_pin_test;
