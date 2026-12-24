use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{
    admin_model::{sample, StepStatus, Workspace},
    limits::Limits,
    wants::Wants,
};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_actions::reduce,
    Manager,
};

fn manager(workspace: Workspace, wants: &[Want]) -> Manager {
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), AzlinConfig::parse("{}").0.updates);
    m.ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    m.ws.workspace.wants = Wants::of(wants);
    m
}

fn overview(m: &Manager) -> Dom {
    crate::ws_overview::page(m, &RefAny::new(0u8), &m.ws.lines())
}

fn topics(m: &Manager) -> Vec<Topic> {
    shown(&m.ws, &m.ws.lines()).into_iter().map(|card| card.topic).collect()
}

static SHOP: &[Want] = &[Want::Office, Want::Website];

#[test]
fn a_shop_has_three_cards_and_each_starts_its_own_thing() {
    let _words = crate::l10n::in_english();
    let m = manager(Workspace::default(), SHOP);
    let cards = shown(&m.ws, &m.ws.lines());
    assert_eq!(cards.iter().map(|card| card.next.act.clone()).collect::<Vec<_>>(), [Act::Start(Step::Email), Act::Start(Step::Website), Act::Start(Step::Files)]);
    assert!(cards.iter().all(|card| card.stands == Stands::NotYet && card.about.is_none()));
    let dom = overview(&m);
    for id in ["workspace-plain-mail-go", "workspace-plain-website-go", "workspace-plain-files-go", "workspace-guide-people", "workspace-guide-domain"] {
        assert!(has_id(&dom, id), "{id}");
    }
    // what a card offers is offered once, and nothing is there to look at
    assert!(!has_id(&dom, "workspace-guide-email") && !has_id(&dom, "workspace-guide-website") && !has_id(&dom, "workspace-plain-more"));
}

#[test]
fn a_card_is_there_for_what_is_wanted_and_for_what_is_there() {
    assert_eq!(topics(&manager(Workspace::default(), &[Want::Website])), [Topic::Website]);
    assert_eq!(topics(&manager(Workspace::default(), &[Want::Team])), [Topic::Mail, Topic::Files]);
    // the sample has a mail server
    assert!(topics(&manager(sample(), &[Want::Website])).contains(&Topic::Mail));
}

#[test]
fn whoever_runs_servers_keeps_the_whole_overview() {
    let _words = crate::l10n::in_english();
    let dom = overview(&manager(sample(), &[Want::Office, Want::Software]));
    assert!(!has_id(&dom, "workspace-plain") && has_id(&dom, "workspace-overview-status"));
}

/// What is wrong is on the card with the button that settles it, and nothing that is wrong is hidden without a word.
#[test]
fn a_fault_is_on_its_card_and_the_technical_part_is_behind_a_button() {
    let _words = crate::l10n::in_english();
    let mut workspace = sample();
    let failed = azworkspace_core::words::Words::new("azworkspace-level-fail");
    for server in workspace.servers.iter_mut().filter(|server| server.roles.contains(&ServerRole::Mail)) {
        server.install.steps.iter_mut().take(1).for_each(|(_, status)| *status = StepStatus::Failed(failed.clone()));
    }
    let mut m = manager(workspace, SHOP);
    let lines = m.ws.lines();
    let cards = shown(&m.ws, &lines);
    let mail = cards.iter().find(|card| card.topic == Topic::Mail);
    assert!(mail.is_some_and(|card| matches!(card.stands, Stands::Broken(Level::Fail)) && card.line.is_some() && card.about.is_some()));
    // every line is on a card, under the cards, or counted beside the button
    let (alone, behind) = others(&m.ws, &lines, &cards);
    let said = cards.iter().filter(|card| card.line.is_some()).count();
    assert_eq!(alone.len() + behind.len() + said, lines.iter().filter(|line| line.level != Level::Ok).count());
    let dom = overview(&m);
    assert!(has_id(&dom, "workspace-plain-more") && !has_id(&dom, "workspace-tiles") && !has_id(&dom, "workspace-check-now"));
    let _effects = reduce(&mut m.ws, Act::Unfold(crate::ws_look::Part::Overview));
    let dom = overview(&m);
    assert!(has_id(&dom, "workspace-tiles") && has_id(&dom, "workspace-check-now"));
}

#[test]
fn a_setup_that_was_stopped_goes_on_from_its_card() {
    let mut workspace = Workspace::default();
    workspace.onboarding.page = azworkspace_core::admin_model::Page::WebAddress;
    workspace.onboarding.furthest = azworkspace_core::admin_model::Page::WebAddress;
    let m = manager(workspace, SHOP);
    let mail = shown(&m.ws, &m.ws.lines()).into_iter().find(|card| card.topic == Topic::Mail);
    assert!(mail.is_some_and(|card| card.stands == Stands::Begun && card.next.act == Act::Resume));
}
