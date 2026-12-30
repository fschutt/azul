//! The share of a customer in the simulation: over some seeds, the same course twice, and whether the checks find a server that
//! shares out nothing.

use super::*;

/// RED when a server shares out by connection, when a place is held longer than its question, or when the line in front of the
/// disk is first come, first served.
#[test]
fn a_laptop_writes_within_a_second_beside_ninety_connections() {
    for seed in 1..=3 {
        let report = course(seed, Sharing::ByCustomer);
        assert!(
            report.problems.is_empty(),
            "seed {seed}: {:?}\n{}",
            report.problems,
            report.story.join("\n")
        );
    }
}

/// Servers for which everybody is the same customer. When the checks do not see it, they prove nothing about the right ones.
#[test]
fn a_server_that_takes_all_for_one_customer_is_found() {
    for seed in 1..=2 {
        let report = course(seed, Sharing::AllAsOne);
        assert!(!report.problems.is_empty(), "{}", report.story.join("\n"));
    }
}

#[test]
fn a_seed_is_one_course_of_events() {
    let (one, two) = (
        course(4, Sharing::ByCustomer),
        course(4, Sharing::ByCustomer),
    );
    assert_eq!(one.story, two.story);
    assert_eq!(one.questions, two.questions);
}
