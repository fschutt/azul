//! What the memory for the states of teams finds again, and what it lets go.

use std::sync::Arc;

use azlin_regbase::{AccountId, LeaderTime};
use azlin_seams::Hash48;
use azlin_teamlog::TeamState;

use super::super::state::TeamStates;
use super::RecentTeams;
use crate::entries::{LogMark, LogOf};

fn account(number: u8) -> AccountId {
    AccountId::from_bytes([number; 16])
}

fn mark(number: u8, run: u8, settled: u64) -> LogMark {
    LogMark {
        account: account(number),
        log: LogOf::Team,
        run: Hash48::from_bytes([run; 48]),
        settled: LeaderTime::from_secs(settled),
        due: None,
    }
}

fn state(number: u8) -> Arc<TeamState> {
    Arc::new(TeamState::empty(account(number)))
}

#[test]
fn a_state_is_found_only_by_its_whole_mark() {
    let teams = RecentTeams::new(100);
    let kept = mark(1, 7, 1_000);
    teams.keep(&kept, state(1));

    assert!(teams.at(&kept).is_some());
    // another history of the same account
    assert!(teams.at(&mark(1, 8, 1_000)).is_none());
    // the same entries, and nobody has settled what waited since then
    assert!(teams.at(&mark(1, 7, 1_001)).is_none());
    // the same values for another account
    assert!(teams.at(&mark(2, 7, 1_000)).is_none());
    let later = LogMark {
        due: Some(LeaderTime::from_secs(2_000)),
        ..kept
    };
    assert!(teams.at(&later).is_none());
}

#[test]
fn over_the_limit_the_state_goes_that_was_used_longest_ago() {
    let teams = RecentTeams::new(2);
    let [one, two, three] = [mark(1, 1, 1), mark(2, 2, 1), mark(3, 3, 1)];
    teams.keep(&one, state(1));
    teams.keep(&two, state(2));
    // now the first one was used last
    assert!(teams.at(&one).is_some());
    teams.keep(&three, state(3));

    assert!(teams.at(&two).is_none());
    assert!(teams.at(&one).is_some());
    assert!(teams.at(&three).is_some());
}

#[test]
fn the_newest_state_stays_also_when_it_is_too_large_alone() {
    let teams = RecentTeams::new(0);
    let [one, two] = [mark(1, 1, 1), mark(2, 2, 1)];
    teams.keep(&one, state(1));
    assert!(teams.at(&one).is_some());
    teams.keep(&two, state(2));
    assert!(teams.at(&one).is_none());
    assert!(teams.at(&two).is_some());
}

#[test]
fn a_state_that_is_kept_twice_counts_once() {
    let teams = RecentTeams::new(2);
    let [one, two] = [mark(1, 1, 1), mark(2, 2, 1)];
    teams.keep(&one, state(1));
    teams.keep(&two, state(2));
    teams.keep(&two, state(2));
    assert!(teams.at(&one).is_some());
}
