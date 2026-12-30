//! What a line has done since it was made. There are no numbers for single accounts, because that table would grow
//! with everybody who was ever here.

use azlin_proto::units::ByteSize;

use crate::drr::Limit;

/// How often work was turned away, by the limit that it met.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Refusals {
    pub too_big: u64,
    pub account_full: u64,
    pub line_full: u64,
    pub too_many_accounts: u64,
    pub server_full: u64,
    pub no_background: u64,
}

impl Refusals {
    pub(crate) fn count(&mut self, limit: Limit) {
        let counter = match limit {
            Limit::TooBig { .. } => &mut self.too_big,
            Limit::AccountFull { .. } => &mut self.account_full,
            Limit::LineFull { .. } => &mut self.line_full,
            Limit::TooManyAccounts { .. } => &mut self.too_many_accounts,
            Limit::ServerFull { .. } => &mut self.server_full,
            Limit::NoBackground => &mut self.no_background,
        };
        *counter = counter.saturating_add(1);
    }
}

/// The sums over all accounts. They stop at the highest number and never begin again at 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// The pieces that customers brought and that were done.
    pub pieces: u64,
    /// What those cost.
    pub cost: ByteSize,
    /// The pieces of the server's own work that were done.
    pub own_pieces: u64,
    pub own_cost: ByteSize,
    pub refused: Refusals,
}
