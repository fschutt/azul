use std::path::PathBuf;

use azworkspace_core::{
    admin_model::{sample, Workspace},
    limits::Limits,
};

use super::*;
use crate::ws::Services;

static ALL: Has = Has { website: true, email: true, files: true, people: true, anything: true, runner: true, server: true, domain: true, database: true };

fn window_on(workspace: Workspace) -> Ws {
    Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None)
}

#[test]
fn a_new_workspace_is_offered_everything_that_fits_the_person_in_order() {
    let has = Has::of(&window_on(Workspace::default()));
    assert_eq!(has, Has::default());
    for who in Who::ANSWERS {
        assert_eq!(left(who, &has), offered(who), "{}", who.name());
    }
    assert!(left(Who::NotSaid, &has).is_empty(), "the question comes first");
}

#[test]
fn nobody_is_offered_more_than_four_things_but_the_experienced() {
    for who in [Who::Business, Who::Team, Who::Builder] {
        assert!((3..=4).contains(&offered(who).len()), "{}", who.name());
        assert!(offered(who).iter().all(|step| STEPS.contains(step)));
    }
    // the way into the workspace of somebody else is for who has not begun one: it stands under the question
    let all: Vec<Step> = STEPS.iter().copied().filter(|step| *step != Step::Join).collect();
    assert_eq!(all.len(), offered(Who::Experienced).len());
    assert!(all.iter().all(|step| offered(Who::Experienced).contains(step)));
}

/// Neither a key nor a server is the first thing that somebody is asked for who wants a website.
#[test]
fn a_shop_is_offered_no_server_and_no_key() {
    for who in [Who::Business, Who::Team] {
        assert!(!offered(who).contains(&Step::Server), "{}", who.name());
    }
    assert!(STEPS.iter().all(|step| step.name() != "key"));
}

#[test]
fn what_is_there_is_not_offered_and_the_others_keep_their_order() {
    let has = Has { email: true, people: true, ..Has::default() };
    assert_eq!(left(Who::Business, &has), [Step::Website, Step::Files]);
    for who in Who::ANSWERS {
        assert!(left(who, &ALL).is_empty(), "{}", who.name());
    }
}

#[test]
fn a_workspace_with_something_in_it_is_not_given_up_for_another_one() {
    assert!(left(Who::Team, &Has::default()).contains(&Step::Join));
    let has = Has::of(&window_on(sample()));
    assert!(has.anything && !left(Who::Team, &has).contains(&Step::Join));
}

#[test]
fn a_database_in_the_list_ends_its_offer() {
    let mut workspace = sample();
    assert!(left(Who::Builder, &Has::of(&window_on(workspace.clone()))).contains(&Step::Database));
    let limits = Limits::default();
    let owner = workspace.people.first().map(|p| p.id.clone()).unwrap_or_default();
    let c = azworkspace_core::pages::PagesCtx { actor: &owner, today: 20_833, limits: &limits };
    assert!(workspace.add_database(&c, "shop", "postgres://db.example.net/shop").is_ok());
    assert!(!left(Who::Builder, &Has::of(&window_on(workspace))).contains(&Step::Database));
}

#[test]
fn every_offer_has_its_own_words_name_and_a_view_of_its_section() {
    for (i, step) in STEPS.iter().enumerate() {
        let (section, view) = step.place();
        assert!(section.views().contains(&view), "{} starts on a view of its section", step.name());
        assert_eq!(step.title(), format!("azworkspace-guide-{}", step.name()));
        for other in &STEPS[i + 1..] {
            assert_ne!(step.name(), other.name());
        }
    }
}

#[test]
fn only_its_own_fact_ends_an_offer() {
    for step in STEPS {
        assert!(!step.done(&Has::default()));
        assert!(step.done(&ALL));
    }
    assert!(Step::People.done(&Has { people: true, ..Has::default() }));
    assert!(!Step::People.done(&Has { files: true, email: true, ..Has::default() }));
}
