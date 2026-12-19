use super::*;

const ALL: Has = Has { key: true, server: true, domain: true, mailbox: true, team: true, page: true };

#[test]
fn a_new_workspace_is_guided_through_every_step_in_order() {
    assert_eq!(left(&Has::default()), STEPS);
    assert_eq!(left(&Has::of(&Workspace::default(), false)), STEPS);
}

#[test]
fn a_step_that_is_done_drops_away_and_the_others_keep_their_order() {
    let has = Has { key: true, server: true, mailbox: true, ..Has::default() };
    assert_eq!(left(&has), [Step::Domain, Step::Team, Step::Page]);
}

#[test]
fn the_guide_is_gone_when_nothing_is_left() {
    assert!(left(&ALL).is_empty());
}

#[test]
fn a_key_chosen_for_the_server_being_added_is_a_key() {
    let has = Has::of(&Workspace::default(), true);
    assert!(has.key && !has.server);
    assert_eq!(left(&has).first(), Some(&Step::Server));
}

#[test]
fn every_step_has_its_own_words_name_and_a_view_of_its_section() {
    for (i, step) in STEPS.iter().enumerate() {
        let (section, view) = step.place();
        assert!(section.views().contains(&view), "{} starts on a view of its section", step.name());
        assert!(step.title().starts_with("azworkspace-guide-"));
        assert!(step.title().ends_with(step.name()));
        for other in &STEPS[i + 1..] {
            assert_ne!(step.name(), other.name());
        }
    }
}

#[test]
fn only_its_own_fact_ends_a_step() {
    for step in STEPS {
        assert!(!step.done(&Has::default()));
        assert!(step.done(&ALL));
    }
    assert!(Step::Team.done(&Has { team: true, ..Has::default() }));
    assert!(!Step::Team.done(&Has { mailbox: true, ..Has::default() }));
}
