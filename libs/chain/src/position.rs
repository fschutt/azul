//! How far the author of a signed thing had read the two lists that say who may write (planning/architecture.md
//! section 5.9). The entry of the files (libs/space-log) and the record of a log (libs/sync-node) both say it,
//! in the same words.

use azlin_regbase::Place;
use azlin_seams::AccountId;

/// How far an author had read the member list of the space and the log of the team.
///
/// Implements planning/architecture.md section 5.9 (the team log and the space chains).
///
/// Caller: the body of an entry in libs/space-log, the author of a record in libs/sync-node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Position {
    /// The place in the member list of the space.
    pub space_chain: Place,
    /// The place in the team log of the account that the space belongs to. A guest who cannot read that log
    /// takes it from the entry before his own.
    pub team_log: Place,
}

/// The account of an author. The ids of two accounts are independent, so a guest with the member id of
/// somebody in the team is somebody else.
///
/// Implements planning/architecture.md section 5.9 (the team log and the space chains).
///
/// Caller: the author of an entry in libs/space-log, the author of a record in libs/sync-node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Home {
    /// The account that the space belongs to.
    Here,
    /// Another account: the author is a guest.
    Elsewhere {
        /// The guest's account.
        account: AccountId,
        /// The place in the team log of that account at which the guest's device is looked up.
        log: Place,
    },
}
