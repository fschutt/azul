//! A limit of zero, and limits that do not fit together, are refused.

use azlin_proto::units::Millis;

use super::*;
use crate::testing::ms;

const ONE: Millis = ms(1);
const TWO: Millis = ms(2);
const ZERO: Millis = ms(0);

#[test]
fn no_limit_is_zero() {
    let zero = |name: &'static str| RuleFault::Zero(name);

    assert_eq!(
        SourceRules::new(0, 1, ONE, ONE, ONE, TWO),
        Err(zero("operators"))
    );
    assert_eq!(
        SourceRules::new(1, 0, ONE, ONE, ONE, TWO),
        Err(zero("pools"))
    );
    assert_eq!(
        SourceRules::new(1, 1, ZERO, ONE, ONE, TWO),
        Err(zero("offset"))
    );
    assert_eq!(
        SourceRules::new(1, 1, ONE, ZERO, ONE, TWO),
        Err(zero("radius"))
    );
    assert_eq!(
        SourceRules::new(1, 1, ONE, ONE, ZERO, TWO),
        Err(zero("reading_lasts"))
    );
    assert_eq!(
        SourceRules::new(1, 1, ONE, ONE, ONE, ZERO),
        Err(zero("check_lasts"))
    );
    assert!(SourceRules::new(1, 1, ONE, ONE, ONE, TWO).is_ok());

    assert_eq!(VoterRules::new(ZERO), Err(zero("reading_lasts")));
    assert!(VoterRules::new(ONE).is_ok());

    assert_eq!(StampRules::new(0, ONE, ONE, ONE), Err(zero("catch_up_ppm")));
    assert_eq!(
        StampRules::new(1, ZERO, ONE, ONE),
        Err(zero("behind_is_normal"))
    );
    assert_eq!(StampRules::new(1, ONE, ZERO, ONE), Err(zero("tell_from")));
    assert_eq!(
        StampRules::new(1, ONE, ONE, ZERO),
        Err(zero("hand_over_after"))
    );
    assert!(StampRules::new(1, ONE, ONE, ONE).is_ok());

    assert_eq!(MassRules::new(ZERO, ONE, TWO), Err(zero("jump")));
    assert_eq!(MassRules::new(ONE, ZERO, TWO), Err(zero("permit_lasts")));
    assert_eq!(MassRules::new(ONE, ONE, ZERO), Err(zero("reference_lasts")));
    assert!(MassRules::new(ONE, ONE, TWO).is_ok());
}

#[test]
fn limits_fit_together() {
    assert_eq!(
        SourceRules::new(1, 1, ONE, ONE, TWO, TWO),
        Err(RuleFault::Order {
            small: "reading_lasts",
            large: "check_lasts"
        })
    );
    assert_eq!(
        MassRules::new(ONE, TWO, TWO),
        Err(RuleFault::Order {
            small: "permit_lasts",
            large: "reference_lasts"
        })
    );

    // Heartbeats that count for as long as two clocks may differ: a late one would look like a wrong clock.
    let voters = VoterRules::new(SourceRules::PLAN.offset()).unwrap();
    assert_eq!(
        TimeRules::new(SourceRules::PLAN, voters, StampRules::PLAN, MassRules::PLAN),
        Err(RuleFault::Order {
            small: "reading_lasts",
            large: "offset"
        })
    );
}

#[test]
fn the_numbers_of_the_plan_fit_together() {
    let made = TimeRules::new(
        SourceRules::PLAN,
        VoterRules::PLAN,
        StampRules::PLAN,
        MassRules::PLAN,
    );
    assert_eq!(made, Ok(TimeRules::PLAN));
}
