//! The heads in the simulation: over many seeds, the same course twice, and whether the checks find a group that is wrong.

use super::*;

fn sound(reports: &[Report]) {
    for report in reports {
        assert!(
            report.problems.is_empty(),
            "seed {}: {:?}\n{}",
            report.seed,
            report.problems,
            report.story.join("\n")
        );
    }
}

/// RED when a server believes that it still leads and answers alone, when an answer that got lost is taken for "it does not
/// count", or when the conflict carries another head than the one that is there.
#[test]
fn two_devices_a_cut_and_a_new_leader_make_one_head_and_one_conflict() {
    let reports: Vec<Report> = (1..=60)
        .map(|seed| two_devices(seed, Counts::WithMostOfAll))
        .collect();
    sound(&reports);
    // the seeds have to reach what the test is about
    let some = |what: &str, is: fn(&Report) -> bool| {
        let number = reports.iter().filter(|report| is(report)).count();
        assert!(number > 0, "no seed in which {what}");
    };
    some("the leader changed", |report| report.leaders >= 2);
    some("the leader changed twice", |report| report.leaders >= 3);
    some("a server had to give an entry up", |report| {
        report.taken_back > 0
    });
    some("a device did not know what became of its head", |report| {
        report.unsure > 0
    });
    some("the first device won", |report| report.winner == Some(0));
    some("the second device won", |report| report.winner == Some(1));
}

/// RED when "nothing was done" is said of a head that counts later, or when a read gives a head that was replaced before it.
#[test]
fn what_three_devices_see_during_twenty_seconds_of_faults_fits_to_one_order() {
    let reports: Vec<Report> = (1..=12)
        .map(|seed| many_heads(seed, Counts::WithMostOfAll))
        .collect();
    sound(&reports);
    let unsure: u64 = reports.iter().map(|report| report.unsure).sum();
    let taken_back: u64 = reports.iter().map(|report| report.taken_back).sum();
    assert!(
        unsure > 0 && taken_back > 0,
        "the faults did not reach the devices"
    );
}

/// A group in which one server is enough gives the same number to two heads. The checks have to see it, else they prove nothing
/// about the right one.
#[test]
fn a_group_that_counts_with_one_server_is_found() {
    let found = (1..=30).filter(|&seed| !two_devices(seed, Counts::WithOne).problems.is_empty());
    assert!(
        found.count() >= 5,
        "a leader that is cut off let a head count, and nobody saw it"
    );
    let found = (1..=6).any(|seed| !many_heads(seed, Counts::WithOne).problems.is_empty());
    assert!(
        found,
        "two histories were written, and they were taken for one"
    );
}

#[test]
fn a_seed_is_one_course_of_events() {
    for seed in [3, 4] {
        let (one, two) = (
            two_devices(seed, Counts::WithMostOfAll),
            two_devices(seed, Counts::WithMostOfAll),
        );
        assert!(!one.story.is_empty());
        assert_eq!(one.story, two.story);
        assert_eq!(one.questions, two.questions);
    }
    let (one, other) = (
        two_devices(5, Counts::WithMostOfAll),
        two_devices(7, Counts::WithMostOfAll),
    );
    assert_ne!(one.story, other.story, "the seed changes something");
}
