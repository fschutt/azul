//! The members of an account check the root that their guests go by.

use azlin_chain::{Signed, TeamHead};
use azlin_regbase::{Beside, Place};
use azlin_seams::Stamp;
use azlin_teamlog::rows::NoRow;
use azlin_teamlog::{settle, TeamState};

/// How the root in a signed head of the own team compares with the team as this device has read it.
///
/// Implements planning/architecture.md section 5.9 (`TeamHead::state`) and section 5.12.
///
/// Caller: `compare`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnRoot {
    /// The same team.
    Right,
    /// The head is at another place than this device, or knows another restore. Read the log and compare again.
    NotThere,
    /// The head names another entry at this place than the one that was read. The log has two histories.
    OtherEntry,
    /// The entries are the same and the root is another one. The storage shows the guests of this account
    /// another team than it has. The signed head is the proof: keep it, and tell the person and the managers.
    Lie,
}

/// Compares the root that the metadata group signed with the team that this device has read itself.
///
/// Every device of a member does it with each new head. So a storage that shows a guest somebody who is not in
/// the team, or somebody as a member who has left, has signed that where the members see it.
///
/// `team` is the state after the newest entry that was read, and not one that was settled to a later time. It
/// is settled here to the time of the head, because an order that waits can come to its end without a new
/// entry, and nobody can go back behind that.
///
/// # Errors
///
/// [`NoRow::Tree`]: the tree could not be made. That says nothing about the head.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: the client of a member, after it has checked the signature of the head and read the log.
pub fn compare(team: &TeamState, head: &Signed<TeamHead>) -> Result<OwnRoot, NoRow> {
    let TeamHead {
        account,
        place,
        state,
        signed,
    } = *head.told();
    let Some(newest) = team.head() else {
        return Ok(OwnRoot::NotThere);
    };
    let here = Place {
        seq: newest.seq,
        hash: newest.hash,
        restores: team.tip().epoch(),
    };
    if account != team.account() {
        return Ok(OwnRoot::NotThere);
    }
    match place.beside(&here) {
        Beside::Same => {}
        Beside::OtherHash => return Ok(OwnRoot::OtherEntry),
        Beside::Before | Beside::After | Beside::EarlierRestore | Beside::LaterRestore => {
            return Ok(OwnRoot::NotThere)
        }
    }
    let root = at_the_time(team, signed).rows()?.root();
    Ok(if root == state {
        OwnRoot::Right
    } else {
        OwnRoot::Lie
    })
}

fn at_the_time(team: &TeamState, time: Stamp) -> TeamState {
    let mut then = team.clone();
    let _what_counts_now = settle(&mut then, time);
    then
}
