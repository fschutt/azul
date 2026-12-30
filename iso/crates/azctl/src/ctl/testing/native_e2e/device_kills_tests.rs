//! The plan of the kills.

use std::collections::BTreeSet;

use super::*;

#[test]
fn twelve_steps_kill_everything_in_both_directions() {
    let steps = plan(1, 12);
    let kinds: BTreeSet<(Dies, During)> = steps.iter().map(|b| (b.dies, b.during)).collect();
    let mut wanted = BTreeSet::new();
    for during in [During::Sending, During::Getting] {
        wanted.insert((Dies::Program, during));
        for its in [true, false] {
            for back in [Back::AtOnce, Back::AfterTheClient] {
                wanted.insert((Dies::Server { its, back }, during));
            }
        }
    }
    assert_eq!(kinds, wanted);
    for blow in &steps {
        // so that some of the film is still to come when the signal is sent
        assert!((5..=90).contains(&blow.percent), "{blow:?}");
        assert!(blow.film >= SHORTEST && blow.film <= LONGEST, "{blow:?}");
    }
}

#[test]
fn a_seed_repeats_its_plan_and_another_one_does_not() {
    assert_eq!(plan(7, 12), plan(7, 12));
    assert_eq!(plan(7, 12)[..5], plan(7, 5)[..]);
    assert_ne!(plan(7, 12), plan(8, 12));
}
