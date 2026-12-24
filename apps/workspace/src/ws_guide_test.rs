use std::path::PathBuf;

use azworkspace_core::{
    admin_model::{sample, Workspace},
    limits::Limits,
};

use super::*;
use crate::ws::Services;

static ALL: Has = Has { website: true, email: true, files: true, people: true, anything: true, runner: true, server: true, domain: true, database: true };

fn anybody(_: Step) -> bool {
    true
}

fn window_on(workspace: Workspace) -> Ws {
    Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None)
}

#[test]
fn a_new_workspace_is_offered_everything_that_fits_the_person_in_order() {
    let has = Has::of(&window_on(Workspace::default()));
    assert_eq!(has, Has::default());
    for want in Want::ALL {
        let wants = Wants::of(&[want]);
        assert_eq!(left(&wants, &has, anybody), offered(&wants), "{}", want.name());
    }
    assert!(left(&Wants::default(), &has, anybody).is_empty(), "the question comes first");
}

#[test]
fn nobody_is_offered_more_than_four_things_but_who_wants_to_see_everything() {
    for first in Want::ANSWERS {
        for second in Want::ANSWERS {
            let offers = left(&Wants::of(&[first, second]), &Has::default(), anybody);
            assert!((2..=SHOWN).contains(&offers.len()), "{} and {}", first.name(), second.name());
        }
    }
    // the way into the workspace of somebody else is for who has not begun one: it stands under the question
    let all: Vec<Step> = STEPS.iter().copied().filter(|step| *step != Step::Join).collect();
    let everything = left(&Wants::of(&[Want::Everything, Want::Office]), &Has::default(), anybody);
    assert_eq!(all.len(), everything.len());
    assert!(all.iter().all(|step| everything.contains(step)));
}

#[test]
fn each_answer_has_its_first_thing_before_the_second_of_another() {
    let shop = Wants::of(&[Want::Office, Want::Website]);
    assert_eq!(left(&shop, &Has::default(), anybody), [Step::Email, Step::Website, Step::People, Step::Domain]);
    // what is there makes room for the next one
    let has = Has { email: true, ..Has::default() };
    assert_eq!(left(&shop, &has, anybody), [Step::Website, Step::People, Step::Domain, Step::Files]);
    // a club has its people first
    assert_eq!(left(&Wants::of(&[Want::Team]), &Has::default(), anybody), [Step::People, Step::Files, Step::Email, Step::Join]);
}

#[test]
fn what_a_person_may_not_do_is_not_offered() {
    let office = Wants::of(&[Want::Office]);
    assert_eq!(left(&office, &Has::default(), |step| step != Step::People), [Step::Email, Step::Files, Step::Join]);
}

/// Neither a key nor a server is the first thing that somebody is asked for who wants a website.
#[test]
fn a_shop_is_offered_no_server_and_no_key() {
    assert!(!offered(&Wants::of(&[Want::Office, Want::Website])).contains(&Step::Server));
    assert!(STEPS.iter().all(|step| step.name() != "key"));
}

#[test]
fn what_is_there_is_not_offered_and_the_others_keep_their_order() {
    let has = Has { email: true, people: true, ..Has::default() };
    assert_eq!(left(&Wants::of(&[Want::Office]), &has, anybody), [Step::Files, Step::Join]);
    assert!(left(&Wants::of(&Want::ALL), &ALL, anybody).is_empty());
}

#[test]
fn a_workspace_with_something_in_it_is_not_given_up_for_another_one() {
    assert!(left(&Wants::of(&[Want::Office]), &Has::default(), anybody).contains(&Step::Join));
    let has = Has::of(&window_on(sample()));
    assert!(has.anything && !left(&Wants::of(&[Want::Office]), &has, anybody).contains(&Step::Join));
}

#[test]
fn a_database_in_the_list_ends_its_offer() {
    let mut workspace = sample();
    assert!(left(&Wants::of(&[Want::Software]), &Has::of(&window_on(workspace.clone())), anybody).contains(&Step::Database));
    let limits = Limits::default();
    let owner = workspace.people.first().map(|p| p.id.clone()).unwrap_or_default();
    let c = azworkspace_core::pages::PagesCtx { actor: &owner, today: 20_833, limits: &limits };
    assert!(workspace.add_database(&c, "shop", "postgres://db.example.net/shop").is_ok());
    assert!(!left(&Wants::of(&[Want::Software]), &Has::of(&window_on(workspace)), anybody).contains(&Step::Database));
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
