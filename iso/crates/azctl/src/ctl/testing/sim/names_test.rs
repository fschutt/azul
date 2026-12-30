//! One name for two devices, over many seeds, the same course twice, and whether the checks find a group that is wrong.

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
/// count", or when the conflict carries another hash than that of the bytes that are there.
#[test]
fn two_devices_a_cut_and_a_new_leader_make_one_object_and_one_conflict() {
    let reports: Vec<Report> = (1..=60)
        .map(|seed| one_name(seed, Counts::WithMostOfAll))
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
    some("a device did not know what became of its wish", |report| {
        report.unsure > 0
    });
    some("the first device won", |report| report.winner == Some(0));
    some("the second device won", |report| report.winner == Some(1));
    // this line comes only from the time in which the network changes
    some("the reader saw the name before the end", |report| {
        let mut lines = report.story.iter();
        lines.any(|line| line.ends_with("the reader sees the name 2"))
    });
}

/// RED when "nothing was done" is said of a commit that counts later, when an upload that was taken back gets its name after all,
/// when a server gives out an object that the others do not have, or when somebody who asks once more in a whole network does not
/// hear who has the name.
#[test]
fn what_three_devices_are_told_during_twenty_seconds_of_faults_is_so_at_the_end() {
    let reports: Vec<Report> = (1..=12)
        .map(|seed| many_names(seed, Counts::WithMostOfAll))
        .collect();
    sound(&reports);
    let unsure: u64 = reports.iter().map(|report| report.unsure).sum();
    let taken_back: u64 = reports.iter().map(|report| report.taken_back).sum();
    assert!(
        unsure > 0 && taken_back > 0,
        "the faults did not reach the devices"
    );
    let told = |what: &str| {
        let lines = reports.iter().flat_map(|report| &report.story);
        lines.filter(|line| line.contains(what)).count()
    };
    for what in [": Mine", ": Other(", ": NotDone", ": Unsure"] {
        assert!(told(what) > 0, "no device was told{what}");
    }
    assert!(
        told("the reader sees the name") > 0,
        "the reader saw no name"
    );
}

/// A group in which one server is enough gives one name to two devices. The checks have to see it, else they prove nothing about
/// the right one.
#[test]
fn a_group_that_counts_with_one_server_is_found() {
    let found = (1..=30).filter(|&seed| !one_name(seed, Counts::WithOne).problems.is_empty());
    assert!(
        found.count() >= 5,
        "a leader that is cut off gave the name away, and nobody saw it"
    );
    let found = (1..=6).any(|seed| !many_names(seed, Counts::WithOne).problems.is_empty());
    assert!(
        found,
        "what the devices were told was not so, and nobody saw it"
    );
}

/// RED when the check itself lets something wrong pass.
#[test]
fn the_check_knows_a_lie() {
    let (mine, other) = (pack_name(&bytes(0, 1)), pack_name(&bytes(1, 1)));
    let told = |knows, there| was_told_the_truth(0, 1, knows, there).is_ok();
    assert!(told(Knows::Mine, Some(mine)));
    assert!(!told(Knows::Mine, Some(other)));
    assert!(!told(Knows::Mine, None));
    assert!(told(Knows::Other(other), Some(other)));
    assert!(!told(Knows::Other(other), None));
    assert!(!told(Knows::Other(mine), Some(mine)));
    assert!(told(Knows::NotDone, None));
    assert!(told(Knows::NotDone, Some(other)));
    assert!(!told(Knows::NotDone, Some(mine)));
    assert!(told(Knows::Unsure, Some(mine)));

    let mut seen = Seen::default();
    seen.sees(1, Sight::NotThere).unwrap();
    seen.sees(1, Sight::Object(mine)).unwrap();
    seen.sees(1, Sight::NoAnswer).unwrap();
    seen.sees(1, Sight::Object(mine)).unwrap();
    seen.sees(2, Sight::Object(other)).unwrap();
    seen.sees(1, Sight::Object(other)).unwrap_err();
    seen.sees(1, Sight::NotThere).unwrap_err();
}

#[test]
fn a_seed_is_one_course_of_events() {
    for seed in [3, 4] {
        let (one, two) = (
            one_name(seed, Counts::WithMostOfAll),
            one_name(seed, Counts::WithMostOfAll),
        );
        assert!(!one.story.is_empty());
        assert_eq!(one.story, two.story);
        assert_eq!(one.questions, two.questions);
    }
    let (one, other) = (
        one_name(5, Counts::WithMostOfAll),
        one_name(7, Counts::WithMostOfAll),
    );
    assert_ne!(one.story, other.story, "the seed changes something");
}
