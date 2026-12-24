use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::words::Words;

use super::*;
use crate::{has_id, ws_jobs::WsResult};

/// "Could not be saved" went away with the next press of any button.
#[test]
fn a_failed_save_stands_over_the_page_until_one_succeeds() {
    let _words = crate::l10n::in_english();
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    let app = RefAny::new(());
    let shows = |m: &Manager| {
        let page = body(m, &app, &[]);
        (has_id(&page, "workspace-not-saved"), has_id(&page, "workspace-notice"))
    };
    assert_eq!(shows(&m), (false, false));
    crate::ws_jobs::apply(&mut m.ws, WsResult::Saved(Err(Words::new("azworkspace-model-save-failed").arg("path", "/nowhere"))));
    assert_eq!(shows(&m), (true, false), "said once, not twice");
    ws_actions::reduce(&mut m.ws, Act::Dismiss);
    assert_eq!(shows(&m), (true, false));
    assert!(ws_actions::reduce(&mut m.ws, Act::Access(AccessAct::Tick)).contains(&ws_actions::Effect::Save), "the button tries again");
    crate::ws_jobs::apply(&mut m.ws, WsResult::Saved(Ok(())));
    assert_eq!(shows(&m), (false, false));
}

/// The sentence about the lock is the only one with a way into the settings.
#[test]
fn the_sentence_about_the_lock_leads_to_the_settings() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    for (key, expected) in [(crate::ws_lock::TOLD, true), ("azworkspace-file-no-servers", false)] {
        let line = notice(&app, &Words::new(key));
        assert_eq!(has_id(&line, "workspace-notice-settings"), expected, "{key}");
        assert!(has_id(&line, "workspace-dismiss"));
    }
}

/// A folder of AzDrive that came during the first setup was kept, and nothing said so.
#[test]
fn a_folder_that_waits_for_the_end_of_the_first_setup_is_named_below_it() {
    let _words = crate::l10n::in_english();
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    let shown = |m: &Manager| below_setup(&m.ws).iter().filter(|line| has_id(line, "workspace-waiting")).count();
    m.ws.onboarding_open = true;
    assert_eq!(shown(&m), 0);
    crate::ws_waiting::add(&mut m.ws, crate::wish::Wish::Deploy("/home/anna/Garden shop".to_string()));
    assert_eq!(shown(&m), 1);
    m.ws.onboarding_open = false;
    assert_eq!(shown(&m), 0, "the page itself has the line then");
}
