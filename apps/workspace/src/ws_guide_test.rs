use super::*;

static ALL: Has = Has { key: true, runner: true, domain: true, mailbox: true, team: true, page: true, database: true };

#[test]
fn a_new_workspace_is_guided_through_every_step_in_order() {
    assert_eq!(left(&Has::default()), STEPS);
    assert_eq!(left(&Has::of(&Workspace::default(), false)), STEPS);
}

#[test]
fn a_step_that_is_done_drops_away_and_the_others_keep_their_order() {
    let has = Has { key: true, runner: true, mailbox: true, ..Has::default() };
    assert_eq!(left(&has), [Step::Domain, Step::Team, Step::Page, Step::Database]);
}

#[test]
fn the_guide_is_gone_when_nothing_is_left() {
    assert!(left(&ALL).is_empty());
}

#[test]
fn a_key_chosen_for_the_runner_being_added_is_a_key() {
    let has = Has::of(&Workspace::default(), true);
    assert!(has.key && !has.runner);
    assert_eq!(left(&has).first(), Some(&Step::Runner));
}

#[test]
fn a_server_is_a_runner_and_the_guide_has_no_step_for_a_server() {
    let workspace = azworkspace_core::admin_model::sample();
    let has = Has::of(&workspace, false);
    assert!(has.key && has.runner, "the sample's one server is its first runner");
    assert!(STEPS.iter().all(|step| step.name() != "server"));
    assert_eq!(Step::Runner.title(), "azworkspace-guide-runner");
    assert_eq!(Step::Runner.place(), (Section::Runners, View::Runners));
}

#[test]
fn a_database_is_the_last_step_and_a_plugged_in_one_ends_it() {
    assert_eq!(STEPS.last(), Some(&Step::Database));
    assert_eq!(Step::Database.title(), "azworkspace-guide-database");
    assert_eq!(Step::Database.place(), (Section::Databases, View::Databases));
    let mut workspace = azworkspace_core::admin_model::sample();
    assert!(left(&Has::of(&workspace, false)).contains(&Step::Database));
    let limits = azworkspace_core::limits::Limits::default();
    let owner = workspace.people.first().map(|p| p.address()).unwrap_or_default();
    let c = azworkspace_core::pages::PagesCtx { actor: &owner, today: 20_833, limits: &limits };
    assert!(workspace.put_database(&c, None, "shop", "mysql://shop@db.example.net/shop", azworkspace_core::databases::DbTls::System).is_ok());
    assert!(!left(&Has::of(&workspace, false)).contains(&Step::Database));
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
