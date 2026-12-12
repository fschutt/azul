//! The services: mail, PDF, documents, auth, notifications, numbering, health and search tools.
//!
//! This folder is empty on purpose. It holds the place and the registration function, so that no
//! two lanes edit one file.
//!
//! lane L3c: owns this folder (`services/**`). The mail tools put a mail in the context's
//! [`crate::ctx::Outbox`], the PDF tools render through [`crate::ctx::PdfOut`], and auth uses
//! `azlin-crypto` for every password and key (a password record, never a hash written by hand).

use crate::ctx::ToolRegistry;

/// Registers the tools of this lane.
///
/// lane L3c
pub fn register(reg: &mut ToolRegistry) {
    let _ = reg;
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod mod_test;
