//! The operations: sales, procurement, inventory, returns, hr and project management tools.
//!
//! This folder is empty on purpose. It holds the place and the registration function, so that no
//! two lanes edit one file.
//!
//! lane L3b: owns this folder (`ops/**`). Wave 2 (manufacturing, billing, logistics, e-commerce,
//! imports) registers its tools as not built until the owner picks them up. L3b calls the ledger's
//! signatures (`crate::ledger`) and never edits them.

use crate::ctx::ToolRegistry;

/// Registers the tools of this lane.
///
/// lane L3b
pub fn register(reg: &mut ToolRegistry) {
    let _ = reg;
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod mod_test;
