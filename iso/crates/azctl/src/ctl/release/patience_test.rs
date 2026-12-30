//! The waits of a rollout, second by second and without a clock.

use super::*;

const HEALTHY_IN: Duration = Duration::from_secs(120);
const HOME_IN: Duration = Duration::from_secs(3_600);

/// What a rollout does at each of these looks: the second, and why the gate is shut then.
fn looks(looks: &[(u64, Shut)]) -> Vec<Then> {
    let began = Instant::now();
    let mut patience = Patience::new(began, HEALTHY_IN, HOME_IN);
    let looks = looks.iter();
    looks
        .map(|(second, shut)| patience.after(*shut, began + Duration::from_secs(*second)))
        .collect()
}

/// Half an hour for pieces, and then one heartbeat comes late. RED when the rollout ends there: the two minutes for a server that is
/// not healthy were over long before it became so.
#[test]
fn a_late_heartbeat_after_a_long_repair_does_not_end_the_rollout() {
    let said = looks(&[
        (5, Shut::PiecesAway),
        (1_800, Shut::PiecesAway),
        (1_805, Shut::NotHealthy),
        (1_900, Shut::NotHealthy),
        // all were healthy at this look, so the next two minutes begin anew
        (1_910, Shut::PiecesAway),
        (1_915, Shut::NotHealthy),
        (2_034, Shut::NotHealthy),
    ]);
    assert_eq!(said, [Then::LooksAgain; 7]);
}

#[test]
fn a_server_that_stays_unhealthy_ends_the_rollout_after_two_minutes() {
    let said = looks(&[
        (1_800, Shut::NotHealthy),
        (1_919, Shut::NotHealthy),
        (1_920, Shut::NotHealthy),
    ]);
    assert_eq!(said, [Then::LooksAgain, Then::LooksAgain, Then::GivesUp]);
}

/// RED when a server that comes and goes holds a rollout for ever.
#[test]
fn everything_together_has_an_end() {
    let said = looks(&[
        (3_500, Shut::NotHealthy),
        (3_599, Shut::PiecesAway),
        (3_600, Shut::PiecesAway),
    ]);
    assert_eq!(said, [Then::LooksAgain, Then::LooksAgain, Then::GivesUp]);
    // without a wait for the pieces a server still gets its two minutes
    let began = Instant::now();
    let mut patience = Patience::new(began, HEALTHY_IN, Duration::ZERO);
    let after = |second| began + Duration::from_secs(second);
    assert_eq!(
        patience.after(Shut::PiecesAway, after(119)),
        Then::LooksAgain
    );
    assert_eq!(patience.after(Shut::PiecesAway, after(120)), Then::GivesUp);
}
