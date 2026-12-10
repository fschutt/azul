//! Tests of the optical sizes of a screen (`styles.rs`): the table of steps and the step a size
//! is moved to.

use super::*;

/// The step by the book, without the binary search: the nearest of the table, the smaller one
/// when two are as near.
fn nearest_step_by_scanning(size: u16) -> u16 {
    let mut best = OPTICAL_SIZE_STEPS[0];
    for &step in &OPTICAL_SIZE_STEPS {
        if step.abs_diff(size) < best.abs_diff(size) {
            best = step;
        }
    }
    best
}

#[test]
fn the_steps_are_the_documented_table_in_ascending_order() {
    assert_eq!(
        OPTICAL_SIZE_STEPS,
        [8, 10, 12, 14, 17, 20, 24, 28, 36, 48, 72, 96, 144]
    );
    assert!(
        OPTICAL_SIZE_STEPS.windows(2).all(|pair| pair[0] < pair[1]),
        "the search for a step needs the table sorted, with no step twice"
    );
}

#[test]
fn a_step_is_its_own_step() {
    for step in OPTICAL_SIZE_STEPS {
        assert_eq!(optical_size_step(step), step, "{step}");
    }
}

#[test]
fn no_optical_size_stays_none() {
    assert_eq!(optical_size_step(0), 0);
}

#[test]
fn a_size_goes_to_the_nearest_step_and_halfway_to_the_smaller_one() {
    // (size, step): between 8 and 28 every size, then a few of the wide steps.
    let cases = [
        (9, 8),
        (11, 10),
        (13, 12),
        (15, 14),
        (16, 17),
        (18, 17),
        (19, 20),
        (21, 20),
        (22, 20),
        (23, 24),
        (26, 24),
        (27, 28),
        (32, 28),
        (33, 36),
        (42, 36),
        (43, 48),
        (60, 48),
        (61, 72),
        (84, 72),
        (85, 96),
        (120, 96),
        (121, 144),
    ];
    for (size, step) in cases {
        assert_eq!(optical_size_step(size), step, "{size} px");
    }
}

#[test]
fn a_size_beyond_the_table_goes_to_its_end() {
    for size in 1..8 {
        assert_eq!(optical_size_step(size), 8, "{size} px is below the first step");
    }
    for size in [145, 200, 1000, u16::MAX] {
        assert_eq!(optical_size_step(size), 144, "{size} px is above the last step");
    }
}

#[test]
fn every_size_has_the_step_a_scan_of_the_table_gives() {
    for size in 1..=u16::MAX {
        assert_eq!(optical_size_step(size), nearest_step_by_scanning(size), "{size} px");
    }
}

#[test]
fn a_larger_size_never_has_a_smaller_step() {
    let mut last = 0;
    for size in 1..=300 {
        let step = optical_size_step(size);
        assert!(step >= last, "{size} px: step {step} after {last}");
        last = step;
    }
}

/// The scale of the interface guidelines of Apple that the design of the table was made from: 17,
/// 20, 22 and 28 px are four optical sizes of the system font exactly, and three steps.
#[test]
fn an_app_on_the_type_scale_of_apple_draws_three_instances_instead_of_four() {
    let scale = [17_u16, 20, 22, 28];
    let exact: std::collections::BTreeSet<u16> = scale.iter().copied().collect();
    let stepped: std::collections::BTreeSet<u16> =
        scale.iter().map(|&size| optical_size_step(size)).collect();
    assert_eq!(exact.len(), 4);
    assert_eq!(stepped.into_iter().collect::<Vec<_>>(), [17, 20, 28]);
}

/// The sizes a window sets text in, 8 to 40 px: 33 sizes are nine steps.
#[test]
fn the_sizes_of_text_are_few_steps() {
    let steps: std::collections::BTreeSet<u16> = (8..=40).map(optical_size_step).collect();
    assert_eq!(
        steps.into_iter().collect::<Vec<_>>(),
        [8, 10, 12, 14, 17, 20, 24, 28, 36]
    );
}
