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

fn sample_window() -> Ws {
    let workspace = azworkspace_core::admin_model::sample();
    Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, azworkspace_core::limits::Limits::default(), crate::ws::Services::sample(), None)
}

/// The headings of the two sidebars: whether each is open, and the rows behind it.
fn headings(ws: &Ws) -> Vec<(String, Option<bool>)> {
    sidebar_plan(ws, &ws.lines()).sections.iter().map(|section| (section.dom_id.clone(), section.open)).collect()
}

#[test]
fn a_sidebar_that_was_closed_is_closed_after_the_next_start() {
    let _words = crate::l10n::in_english();
    let mut ws = sample_window();
    assert_eq!(headings(&ws), [("workspace-bar-areas".to_string(), Some(true)), ("workspace-bar-pages".to_string(), Some(true))]);
    let effects = ws_actions::reduce(&mut ws, Act::FoldBar(Bar::Areas, Fold::Closed));
    assert!(effects.contains(&ws_actions::Effect::Save));
    let saved = serde_json::to_string(&ws.workspace).unwrap_or_default();
    let mut next = sample_window();
    next.workspace = serde_json::from_str(&saved).unwrap_or_default();
    assert_eq!(headings(&next), [("workspace-bar-areas".to_string(), Some(false)), ("workspace-bar-pages".to_string(), Some(true))]);
    ws_actions::reduce(&mut next, Act::FoldBar(Bar::Areas, Fold::Open));
    assert_eq!(headings(&next)[0].1, Some(true));
}

/// The lower heading is the name of the area, and one row of each sidebar is the open one, also behind a closed heading.
#[test]
fn the_open_area_and_the_open_page_are_selected_whatever_is_closed() {
    let _words = crate::l10n::in_english();
    let mut ws = sample_window();
    ws.open_section(Section::Mail);
    ws.workspace.closed_bars.set(Bar::Areas, Fold::Closed);
    ws.workspace.closed_bars.set(Bar::Pages, Fold::Closed);
    let plan = sidebar_plan(&ws, &ws.lines());
    let selected: Vec<Vec<&str>> = plan.sections.iter().map(|section| section.rows.iter().filter(|row| row.selected).map(|row| row.dom_id.as_str()).collect()).collect();
    assert_eq!(selected, [["workspace-area-mail"], ["workspace-nav-mail"]]);
    assert_eq!(plan.sections[1].title, "Mail");
}

/// The rail and a phone's bar have the areas and nothing else.
#[test]
fn only_the_areas_are_buttons_of_the_rail() {
    let _words = crate::l10n::in_english();
    let plan = sidebar_plan(&sample_window(), &[]);
    let in_rail = |row: &plan::Row| row.in_rail && !row.icon.is_empty();
    assert!(plan.sections[0].rows.iter().filter(|row| row.tag != ws_nav::ALL_TAG).all(in_rail));
    assert!(!plan.sections[1].rows.iter().any(in_rail));
}
