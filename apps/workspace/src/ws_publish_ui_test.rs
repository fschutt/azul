//! The card that publishes the settings of the runners: what is on it with and without a folder,
//! for a person who may and one who may not, and that it sits on the Runners tab.

use std::path::PathBuf;

use azworkspace_core::{limits::Limits, runners_sample::sample_with_runners};

use super::*;
use crate::{has_id, ws::Services, ws_nav::Section};

fn app() -> RefAny {
    RefAny::new(())
}

fn window(folder: &str) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), Services::sample(), None);
    ws.workspace.drive.folder = folder.to_string();
    ws.open_section(Section::Runners);
    ws
}

#[test]
fn without_a_folder_the_card_asks_for_it_and_offers_the_button_for_it() {
    let _words = crate::l10n::in_english();
    let ws = window("");
    let dom = card_of(&ws, &app());
    for id in ["workspace-publish", "workspace-publish-lead", "workspace-publish-no-folder", "workspace-publish-state", "workspace-publish-go", "workspace-publish-give-folder", "workspace-publish-key-note"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-publish-folder"));
}

#[test]
fn with_a_folder_the_card_names_it_and_does_not_ask_again() {
    let _words = crate::l10n::in_english();
    let ws = window("/home/anna/AzDrive/team");
    let dom = card_of(&ws, &app());
    for id in ["workspace-publish-folder", "workspace-publish-state", "workspace-publish-go"] {
        assert!(has_id(&dom, id), "{id}");
    }
    for id in ["workspace-publish-no-folder", "workspace-publish-give-folder"] {
        assert!(!has_id(&dom, id), "{id}");
    }
}

#[test]
fn the_card_is_on_the_runners_tab_and_not_on_the_others() {
    let _words = crate::l10n::in_english();
    let mut m = crate::Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), azul_appkit::azlin_config::AzlinConfig::parse("{}").0.updates);
    m.ws = window("/home/anna/AzDrive/team");
    let runners = crate::ws_host_runners::page(&m, &app());
    assert!(has_id(&runners, "workspace-publish"), "the Runners tab has the card");
    m.ws.tab = 1;
    let secrets = crate::ws_host_runners::page(&m, &app());
    assert!(!has_id(&secrets, "workspace-publish"), "the Secrets tab has not");
}

#[test]
fn a_person_who_may_not_change_the_runners_sees_the_button_and_one_line_that_says_why() {
    let _words = crate::l10n::in_english();
    let mut ws = window("/home/anna/AzDrive/team");
    assert!(!has_id(&card_of(&ws, &app()), "workspace-publish-not-allowed"), "an owner is not told");
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.local_part == "ben").map(azworkspace_core::admin_model::Person::address);
    assert!(!ws.may_change_runners());
    let dom = card_of(&ws, &app());
    assert!(has_id(&dom, "workspace-publish-go"), "the button is there");
    assert!(has_id(&dom, "workspace-publish-not-allowed"), "and the line says why it is dim");
}
