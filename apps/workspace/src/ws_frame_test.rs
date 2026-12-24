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

/// A folder of AzDrive that comes while a flow is shown is kept, and the page says so.
#[test]
fn a_folder_that_waits_for_the_end_of_a_flow_is_named_over_it() {
    let _words = crate::l10n::in_english();
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    let app = RefAny::new(0u8);
    let shown = |m: &Manager| has_id(&body(m, &app, &m.ws.lines()), "workspace-waiting");
    m.ws.workspace.onboarding.begin();
    m.ws.flows.open(crate::ws_flow::Flow::Email);
    assert!(!shown(&m));
    crate::ws_waiting::add(&mut m.ws, crate::wish::Wish::Deploy("/home/anna/Garden shop".to_string()));
    assert!(shown(&m));
}
