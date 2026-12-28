use std::path::PathBuf;

use azul_appkit::{
    args::AppArgs,
    azlin_config::AzlinConfig,
    ui::{create_kit_in, KitWorld},
};
use azworkspace_core::{admin_model::{sample, ServerRole}, limits::Limits, wants::{Want, Wants}};

use super::*;
use crate::{has_id, ws::{Services, Ws}, ABOUT, SHORTCUTS, SPEC};

fn manager(want: Want) -> Manager {
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), AzlinConfig::parse("{}").0.updates);
    m.kit = create_kit_in(SPEC, ABOUT, &SHORTCUTS, &[], AppArgs::default(), &KitWorld::sandbox());
    m.ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample(), Limits::default(), Services::sample(), None);
    m.ws.workspace.wants = Wants::of(&[want]);
    m
}

fn page_of(m: &mut Manager, view: View) -> Dom {
    m.ws.open_view(Section::Settings, view);
    assert_eq!(m.ws.view(), view);
    page(m, &RefAny::new(0u8))
}

#[test]
fn every_view_of_the_settings_has_its_own_page() {
    let _words = crate::l10n::in_english();
    let mut m = manager(Want::Everything);
    let pages = [
        (View::General, "workspace-page-general"),
        (View::Account, "workspace-page-account"),
        (View::Notices, "workspace-page-notices"),
        (View::Channel, "workspace-settings"),
        (View::Storage, "workspace-page-storage"),
        (View::Advanced, "workspace-page-advanced"),
    ];
    let with_a_row: Vec<View> = Section::Settings.views().iter().copied().filter(|view| view.has_row()).collect();
    assert_eq!(pages.map(|(view, _)| view), with_a_row[..]);
    for (view, id) in pages {
        assert!(has_id(&page_of(&mut m, view), id), "{id}");
    }
}

#[test]
fn the_notices_name_the_runners_only_to_whoever_has_them_in_the_sidebar() {
    let _words = crate::l10n::in_english();
    for (want, runners) in [(Want::Office, false), (Want::Software, true)] {
        let mut m = manager(want);
        m.ws.workspace.runners.secrets.clear();
        for server in &mut m.ws.workspace.servers {
            server.roles.retain(|role| *role != ServerRole::Runner);
        }
        let dom = page_of(&mut m, View::Notices);
        assert!(has_id(&dom, "workspace-notices-trouble"));
        assert_eq!(has_id(&dom, "workspace-notices-joining"), runners, "{want:?}");
    }
}

#[test]
fn advanced_leads_to_the_keys_and_has_the_version() {
    let _words = crate::l10n::in_english();
    let dom = page_of(&mut manager(Want::Everything), View::Advanced);
    for id in ["workspace-settings-keys", "appkit-shortcuts", "workspace-settings-about"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(matches!(ws_sshkeys::open_page(), Act::OpenView(section, number) if section.view_at(number) == View::Keys));
}
