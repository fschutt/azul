//! The Updates section: a card per installed app with its buttons, Update all, the update of the invented apps of a
//! scene, the empty section, and the update settings in the frame's look.

use azul::prelude::RefAny;
use azul_appkit::azlin_config::UpdatesSection;

use super::*;
use crate::{has_id, model::sample_installed};

fn manager() -> Manager {
    Manager::for_test(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), UpdatesSection::default())
}

#[test]
fn every_installed_app_is_a_card_and_an_app_with_a_newer_version_has_update() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    m.apps = sample_installed(1_800_000_000);
    m.sample_apps = true;
    let dom = apps_page(&m, &RefAny::new(0u8));
    for a in &m.apps {
        assert!(has_id(&dom, &format!("workspace-row-{}", a.entry.key)), "{}", a.entry.key);
        let newer = matches!(a.status, Status::Available(_));
        assert_eq!(has_id(&dom, &format!("workspace-update-{}", a.entry.key)), newer, "{}", a.entry.key);
        assert!(has_id(&dom, &format!("workspace-uninstall-{}", a.entry.key)));
    }
    assert!(has_id(&dom, "workspace-update-all"));
    assert!(!has_id(&dom, "workspace-check"), "the app looks by itself");
    assert!(has_id(&dom, "workspace-install-start"), "another app can be installed");
    assert!(!has_id(&dom, "workspace-no-source"), "the invented apps need no source");
}

/// The switch "Keep apps up to date automatically" says who puts a new version in place. Without a look an old app was called up to date.
#[test]
fn the_apps_are_looked_at_also_when_none_updates_itself() {
    let mut m = manager();
    m.apps = sample_installed(1_800_000_000);
    m.sample_apps = true;
    for a in &mut m.apps {
        a.autoupdate = false;
    }
    let now = 1_800_000_000;
    m.last_check_unix = now - crate::CHECK_SOON_SECS;
    assert!(!apps::look_is_due(&m, now), "all are known, and another page is open");
    m.last_check_unix = now - crate::CHECK_EVERY_SECS;
    assert!(apps::look_is_due(&m, now));

    m.last_check_unix = now - crate::CHECK_SOON_SECS;
    m.ws.open_section(crate::ws_nav::Section::Updates);
    assert!(apps::look_is_due(&m, now), "somebody looks at the page");
    m.last_check_unix = now - 1;
    assert!(!apps::look_is_due(&m, now));
    m.ws.open_section(crate::ws_nav::Section::Overview);
    m.apps[0].status = Status::Unchecked;
    m.last_check_unix = now - crate::CHECK_SOON_SECS;
    assert!(apps::look_is_due(&m, now), "one is not known yet");
    m.busy = true;
    assert!(!apps::look_is_due(&m, now));
}

#[test]
fn an_update_of_the_invented_apps_puts_the_new_version_in_place_and_offers_revert() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    m.apps = sample_installed(1_800_000_000);
    m.sample_apps = true;
    let before = apps::updatable_count(&m);
    assert!(before >= 2);
    let one = m.apps.iter().find(|a| matches!(a.status, Status::Available(_))).cloned().expect("an app with an update");
    let release = match &one.status {
        Status::Available(r) => Some(r.clone()),
        _ => None,
    };
    let newer = release.as_ref().map(|r| r.version.clone()).unwrap_or_default();
    apps::sample_update(&mut m, &[(one.clone(), release)]);
    let after = m.apps.iter().find(|a| a.entry.key == one.entry.key).expect("still installed");
    assert_eq!(after.registration.version, newer);
    assert_eq!(after.status, Status::UpToDate);
    assert_eq!(after.previous.as_deref(), Some(one.registration.version.as_str()));
    assert_eq!(apps::updatable_count(&m), before - 1);
    assert_eq!(m.ws.updates_ready, Some(before - 1), "the Overview counts what is left");
    let dom = apps_page(&m, &RefAny::new(0u8));
    assert!(has_id(&dom, &format!("workspace-revert-{}", one.entry.key)));
    assert!(!has_id(&dom, &format!("workspace-update-{}", one.entry.key)));
    assert!(has_id(&dom, "workspace-updates-notice"), "the page says it was updated");
}

#[test]
fn an_empty_section_offers_the_install_on_a_computer_and_not_on_a_phone() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    let dom = apps_page(&m, &RefAny::new(0u8));
    assert!(has_id(&dom, "workspace-updates-empty"));
    assert!(has_id(&dom, "workspace-install-start"));
    m.ws.set_phone(true);
    let dom = apps_page(&m, &RefAny::new(0u8));
    assert!(has_id(&dom, "workspace-updates-empty"));
    assert!(!has_id(&dom, "workspace-install-start"), "a phone installs no apps");
}

#[test]
fn the_update_settings_have_the_channel_auto_update_the_source_and_the_group() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    m.apps = sample_installed(1_800_000_000);
    let dom = settings_page(&m, &RefAny::new(0u8));
    for id in ["workspace-autoupdate-all", "workspace-channel-all", "workspace-source", "workspace-settings-this-computer", "workspace-channel-azwriter"] {
        assert!(has_id(&dom, id), "{id}");
    }
}

#[test]
fn a_retired_app_says_that_it_is_no_longer_updated_and_offers_only_uninstall() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    let mut one = sample_installed(1_800_000_000).remove(0);
    one.entry = model::entry("azpasswordmanager").expect("still known");
    one.status = Status::Unchecked;
    one.previous = Some("0.1.0".to_string());
    m.apps = vec![one];
    m.sample_apps = true;
    assert!(versions(&m.apps[0]).ends_with("no longer updated"), "{}", versions(&m.apps[0]));
    let dom = apps_page(&m, &RefAny::new(0u8));
    assert!(has_id(&dom, "workspace-uninstall-azpasswordmanager"));
    assert!(!has_id(&dom, "workspace-update-azpasswordmanager") && !has_id(&dom, "workspace-revert-azpasswordmanager"));
    assert!(!has_id(&settings_page(&m, &RefAny::new(0u8)), "workspace-channel-azpasswordmanager"), "it has no channel to choose");
    m.apps[0].owner = Owner::Homebrew;
    let dom = apps_page(&m, &RefAny::new(0u8));
    assert!(!has_id(&dom, "workspace-copy-azpasswordmanager"), "there is no command that updates it");
    // whoever has only this one still gets to the install of the others, on the Overview too
    assert!(!crate::any_app(&m), "it does not count as an app of the computer");
    assert!(has_id(&dom, "workspace-install-start"));
    // a new user is first asked what the workspace is for: answer it with "office", so that the pages are shown
    m.ws.workspace.wants = azworkspace_core::wants::Wants::of(&[azworkspace_core::wants::Want::Office]);
    // this build can fetch nothing and no package manager is here: the Overview does not start with a way that ends at a grey button
    assert_eq!(crate::install_way(&m), crate::InstallWay::Blocked("azworkspace-ready-no-key"));
    let overview = crate::ws_overview::page(&m, &RefAny::new(0u8), &[]);
    assert!(!has_id(&overview, "workspace-install-card"));
    m.updates = azul_appkit::azlin_config::AzlinConfig::parse(r#"{"updates": {"allow_unsigned": true}}"#).0.updates;
    assert_eq!(crate::install_way(&m), crate::InstallWay::Blocked("azworkspace-ready-no-source"));
    m.updates.manifest_url = Some("https://example.org/updates.json".to_string());
    assert_eq!(crate::install_way(&m), crate::InstallWay::Open);
    let overview = crate::ws_overview::page(&m, &RefAny::new(0u8), &[]);
    assert!(has_id(&overview, "workspace-install-card"));
    m.apps = sample_installed(1_800_000_000);
    assert!(crate::any_app(&m));
}

#[test]
fn an_app_that_did_not_open_after_its_update_says_so_and_offers_the_version_before() {
    use azul_appkit::update::{opened::DidNotOpen, seen::Hole};
    let _words = crate::l10n::in_english();
    let mut m = manager();
    m.apps = sample_installed(1_800_000_000);
    m.sample_apps = true;
    m.apps[0].previous = Some("0.0.1".into());
    let one = m.apps[0].clone();
    let key = one.entry.key;
    let line = DidNotOpen { version: one.registration.version.clone(), back: "0.0.1".into(), hole: Hole::Known };
    m.did_not_open = vec![(key.to_string(), line.clone())];
    let dom = apps_page(&m, &RefAny::new(0u8));
    assert!(has_id(&dom, &format!("workspace-go-back-{key}")));
    assert!(!has_id(&dom, &format!("workspace-revert-{key}")), "one button for one thing");
    let shown = format!("{dom:?}");
    assert!(shown.contains("did not open") && shown.contains("has a known security hole"), "it is said before the click");
    // the version that is there now is another one
    m.did_not_open = vec![(key.to_string(), DidNotOpen { version: "9.9.9".into(), ..line })];
    assert!(!has_id(&apps_page(&m, &RefAny::new(0u8)), &format!("workspace-go-back-{key}")));
}

#[test]
fn automatic_updates_that_are_off_are_said_and_the_apps_are_checked_all_the_same() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    assert!(!apps::has_one_to_check(&m), "no app is there");
    m.apps = sample_installed(1_800_000_000);
    m.sample_apps = true;
    let says = |m: &Manager| format!("{:?}", apps_page(m, &RefAny::new(0u8))).contains("Automatic updates are off");
    for a in &mut m.apps {
        a.autoupdate = true;
    }
    assert!(!says(&m));
    for a in &mut m.apps {
        a.autoupdate = false;
    }
    assert!(says(&m) && apps::has_one_to_check(&m));
    for a in &mut m.apps {
        a.entry = model::entry("azpasswordmanager").expect("still known");
    }
    assert!(!says(&m) && !apps::has_one_to_check(&m), "nobody updates these any more");
}

#[test]
fn a_revert_to_a_version_with_a_hole_says_so_and_does_not_promise_a_skip() {
    use azul_appkit::update::seen::Hole;
    let _words = crate::l10n::in_english();
    for (hole, says, is_skipped) in [
        (Hole::Known, "has a known security hole", false),
        (Hole::NoneKnown, "is skipped from now on", true),
        (Hole::NotKnown, "is skipped from now on", true),
    ] {
        let mut m = manager();
        m.apps = sample_installed(1_800_000_000);
        let key = m.apps[0].entry.key;
        let registration = m.apps[0].registration.clone();
        apps::reverted(&mut m, key, Ok(("9.9.9".into(), registration)), hole);
        assert!(m.notice.contains(says), "{hole:?}: {}", m.notice);
        assert_eq!(matches!(m.apps[0].status, Status::Skipped(_)), is_skipped, "{hole:?}");
    }
}
