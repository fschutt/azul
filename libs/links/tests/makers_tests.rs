//! Who makes a link, and for whom at most: `link_policy.makers` and `external_sharing` together.
//!
//! Implements planning/architecture.md sections 5.10 (`link_policy`, `external_sharing`) and 5.12.

mod common;

use azlin_links::{
    apply_policy, rules_for, update, validate, Audience, Change, Maker, NotAMaker, OptionName, Standing,
    UpdateRefusal,
};
use azlin_policy::{AudienceClass, ExternalSharing, LinkMakers, LinkPolicy};
use common::{build, creator, every_audience, facts_for, opts, NOW};

fn made_by(makers: LinkMakers) -> LinkPolicy {
    LinkPolicy {
        makers,
        ..LinkPolicy::allow_all()
    }
}

/// Each rule against each person. The table is written out, so that it can be read beside the plan.
#[test]
fn who_makes_a_link_and_for_whom() {
    use Standing::{Edits, Manages, Reads};
    let table = [
        (LinkMakers::Readers, Reads, [true, true, true]),
        (LinkMakers::Editors, Edits, [false, true, true]),
        (LinkMakers::Managers, Manages, [false, false, true]),
    ];
    for (makers, needed, may) in table {
        let rules = made_by(makers);
        for (standing, may) in [Reads, Edits, Manages].into_iter().zip(may) {
            let answer = rules_for(Maker::AtHome(standing), &rules, ExternalSharing::Allowed);
            let wanted = if may {
                Ok(rules.clone())
            } else {
                Err(NotAMaker::Needs(needed))
            };
            assert_eq!(answer, wanted, "{makers:?}, somebody who {standing:?}");
        }
        assert_eq!(
            rules_for(Maker::Guest, &rules, ExternalSharing::Allowed),
            Err(NotAMaker::Guest),
            "{makers:?}: a guest"
        );
    }
}

/// A company shares only inside the company. Each audience is asked in the way in which a link is made.
#[test]
fn nothing_goes_outside_an_account_that_shares_only_inside() {
    let maker = Maker::AtHome(Standing::Manages);
    let of_the_account = made_by(LinkMakers::Readers);
    let inside = rules_for(maker, &of_the_account, ExternalSharing::SameWorkspaceOnly).unwrap();
    let outside = [
        AudienceClass::Anyone,
        AudienceClass::SignedIn,
        AudienceClass::Approval,
    ];
    for audience in every_audience() {
        let class = audience.class();
        let options = opts(audience);
        let validated = validate(&options, &facts_for(&options)).unwrap();
        let answer = apply_policy(validated, &inside, NOW);
        assert_eq!(answer.is_err(), outside.contains(&class), "{class:?}");
        if let Err(violations) = answer {
            assert!(violations
                .iter()
                .any(|violation| violation.options().contains(&OptionName::Audience)));
        }
    }
}

/// The rule holds for a change too: a link for the members becomes none for everybody.
#[test]
fn a_link_for_the_members_does_not_open_to_everybody_later() {
    let maker = Maker::AtHome(Standing::Manages);
    let of_the_account = made_by(LinkMakers::Readers);
    let inside = rules_for(maker, &of_the_account, ExternalSharing::SameWorkspaceOnly).unwrap();
    let mut link = build(opts(Audience::Members));
    let before = link.clone();
    let by = creator();
    let answer = update(&mut link, Change::Audience(Audience::SignedIn), &by, &inside, NOW);
    assert!(matches!(answer, Err(UpdateRefusal::Policy(_))), "{answer:?}");
    assert_eq!(link, before);
    let allowed = LinkPolicy::allow_all();
    update(&mut link, Change::Audience(Audience::SignedIn), &by, &allowed, NOW).unwrap();
}
