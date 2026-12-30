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

/// RED when a kill that came too late counts as one.
#[test]
fn a_round_in_which_no_program_died_at_work_does_not_count() {
    let blows = plan(7, 6);
    let ends = |of_a_program: &dyn Fn(u32) -> Came| -> Vec<(Blow, Came)> {
        let done = || Came::Done(serde_json::Value::Null);
        let came = |blow: &Blow| match blow.dies {
            Dies::Program => of_a_program(blow.number),
            Dies::Server { .. } => done(),
        };
        blows.iter().map(|blow| (*blow, came(blow))).collect()
    };
    let all_too_late = ends(&|_| Came::Done(serde_json::Value::Null));
    assert!(a_program_died_at_work(&all_too_late).is_err());
    let last = blows.iter().rfind(|blow| blow.dies == Dies::Program);
    let last = last.expect("six steps have a program that dies").number;
    let one = ends(&|number| {
        if number == last {
            Came::Killed
        } else {
            Came::Done(serde_json::Value::Null)
        }
    });
    assert_eq!(a_program_died_at_work(&one), Ok(()));
    // A round of two steps kills servers only.
    assert_eq!(
        a_program_died_at_work(&ends(&|_| Came::Killed)[..2]),
        Ok(())
    );
}
