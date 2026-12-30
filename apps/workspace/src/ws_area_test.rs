use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{
    admin_model::{sample, Install, Workspace},
    limits::Limits,
    wants::{Want, Wants},
};

use super::*;
use crate::{has_id, ws::Services, ws_lines::MailState};

fn manager(workspace: Workspace, wants: &[Want]) -> Manager {
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), AzlinConfig::parse("{}").0.updates);
    m.ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    m.ws.workspace.wants = Wants::of(wants);
    m
}

fn mail_page(m: &mut Manager) -> Dom {
    m.ws.open_section(Section::Mail);
    crate::ws_mail::page(m, &RefAny::new(0u8), &m.ws.lines())
}

#[test]
fn mail_that_nobody_set_up_is_one_sentence_and_one_button() {
    let _words = crate::l10n::in_english();
    let dom = mail_page(&mut manager(Workspace::default(), &[Want::Office]));
    assert!(has_id(&dom, "workspace-page-mail") && has_id(&dom, "workspace-mail-start"));
    assert!(!has_id(&dom, "workspace-area-mail") && !has_id(&dom, "workspace-mail-steps") && !has_id(&dom, "workspace-mail-reason"));
}

#[test]
fn mail_that_is_half_set_up_shows_the_steps_and_the_button_of_the_next_one() {
    let _words = crate::l10n::in_english();
    let mut workspace = sample();
    workspace.servers[0].install = Install::default();
    let mut m = manager(workspace, &[Want::Office]);
    assert_eq!(crate::ws_lines::mail_state(&m.ws.workspace), MailState::SettingUp);
    let dom = mail_page(&mut m);
    assert!(has_id(&dom, "workspace-mail-steps") && has_id(&dom, "workspace-setup-go-0"));
    assert!(!has_id(&dom, "workspace-mail-start") && !has_id(&dom, "workspace-mail-add"), "one main button");
    assert!(!has_id(&dom, "workspace-mail-continue"), "the pages of the setup are finished: there is no page to go on with");
    m.ws.workspace.onboarding.finished = false;
    assert!(has_id(&mail_page(&mut m), "workspace-mail-continue"), "whoever paused the pages finds the way back on the page of the mail");
}

#[test]
fn mail_that_works_shows_the_pages_below_that_fit_the_person() {
    let _words = crate::l10n::in_english();
    let ids = |wants: &[Want]| {
        let dom = mail_page(&mut manager(sample(), wants));
        assert!(has_id(&dom, "workspace-mail-add"));
        (1..Section::Mail.views().len()).filter(|n| has_id(&dom, &format!("workspace-area-mail-{n}"))).map(|n| Section::Mail.views()[n]).collect::<Vec<View>>()
    };
    assert_eq!(ids(&[Want::Office]), [View::Mailboxes, View::Sync]);
    assert_eq!(ids(&[Want::Everything]), Section::Mail.views()[1..]);
}

#[test]
fn the_page_of_the_updates_leads_to_the_apps_and_the_servers() {
    let _words = crate::l10n::in_english();
    let mut m = manager(sample(), &[Want::Everything]);
    m.ws.open_section(Section::Updates);
    let dom = updates(&m, &RefAny::new(0u8), &m.ws.lines());
    for n in 1..Section::Updates.views().len() {
        assert!(has_id(&dom, &format!("workspace-area-updates-{n}")), "{n}");
    }
    assert!(!has_id(&dom, "workspace-area-go"), "nothing is to be updated");
}

#[test]
fn an_app_that_nobody_could_look_at_is_not_called_up_to_date() {
    let mut m = manager(sample(), &[Want::Everything]);
    assert_eq!(apps::updates_ready(&m), Some(0), "no app is installed");
    m.apps = crate::model::sample_installed(1_800_000_000);
    for a in &mut m.apps {
        a.status = crate::model::Status::UpToDate;
    }
    assert_eq!(apps::updates_ready(&m), Some(0));
    for status in [crate::model::Status::Unchecked, crate::model::Status::Checking, crate::model::Status::Failed("no answer".to_string())] {
        m.apps[0].status = status;
        assert_eq!(apps::updates_ready(&m), None);
    }
}
