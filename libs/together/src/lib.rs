//! Several people in one document at once, as in Google Docs.
//!
//! [`Together`] joins three things that know nothing of each other: the merge of azlin-doc-sync, the document's
//! folder of azlin-space-kit (the signed list of who may, the key, the signed log, who has it open), and the
//! connections between the devices. An app gives it the events of its endpoint and a [`Together::tick`] a few times
//! a second, edits `Together::replica`, and draws what [`Together::others`] says. It has no window, no azul types,
//! and one thread of its own for the folder, which may be slow.
//!
//! # Two kinds of messages
//!
//! - **Momentary**: caret, selection, pointer, the part of the document somebody sees, "is typing". Only the newest
//!   counts, ten a second at the most, never stored; one that is lost is made good by the next.
//! - **Lasting**: the steps of the document. They go to everybody who is connected at once, and every few seconds,
//!   signed, into the document's log, which everybody reads. What was lost on the way is asked for again or comes
//!   with the log, in any order.
//!
//! # Who may
//!
//! Connections give nobody a right. Whoever connects says who they are, signed for this one connection
//! (`Document::prove`), and hears nothing before that is checked against the signed list. A step of somebody who
//! may only read is dropped by every receiver, and so is their line by every reader of the log. When somebody is
//! put out, or a link is stopped, their connections end and the document gets a new key.
//!
//! # Where the document lies
//!
//! On a drive that all of them read: then nobody has to be there for anybody else. Or on the device of one of them
//! ("join me"): that device serves the folder to its guests (`azlin_space_kit::desk`), and nothing opens when it is
//! gone. The rest is the same.
//!
//! # Limits
//!
//! In [`limits`]. What is too much is dropped and comes again later; nothing a stranger or a member sends stops the
//! program.
//!
//! # Why a crate and not a part of azul_appkit
//!
//! It has no azul types, and azul_appkit cannot hold it: azlin-room-core, whose rule of who dials whom it uses,
//! is made of azul_appkit.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]

mod files;
mod frame;
pub mod invite;
pub mod limits;
mod phone;
mod together;
mod worker;

pub use azlin_doc_sync as doc_sync;
pub use azlin_space_kit::documents::{Document, DocumentLinkInfo, Right, Writer};
pub use files::{Files, Folder};
pub use frame::View;
pub use together::{left_copy, LeftCopy, Maker, Other, Report, Send, Setup, Together};
