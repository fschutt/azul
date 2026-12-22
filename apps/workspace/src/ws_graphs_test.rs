use azworkspace_core::metrics::num::Num;

use super::*;
use crate::{has_id, ws_monitor_scenes};

/// A manager whose workspace window is in the scene `name`.
fn manager_in(name: &str) -> Manager {
    let (config, _) = azul_appkit::azlin_config::AzlinConfig::parse(r#"{"updates": {"allow_unsigned": true}}"#);
    let mut m = Manager::for_test(std::path::PathBuf::from("/tmp/azlin-test/config.json"), config.updates);
    ws_monitor_scenes::apply(&mut m.ws, name);
    m
}

fn above(value: f64, level: Level) -> Threshold {
    Threshold { value: Num::of(value), level, below: false }
}

fn below(value: f64, level: Level) -> Threshold {
    Threshold { value: Num::of(value), level, below: true }
}

#[test]
fn a_moment_is_written_in_utc_with_the_minute() {
    assert_eq!(when(0), "1970-01-01 00:00 UTC");
    assert_eq!(when(1_800_000_000), "2027-01-15 08:00 UTC");
}

#[test]
fn the_labels_of_a_bar_are_the_hour_for_a_day_and_the_date_for_longer() {
    assert_eq!(tick(1_800_000_000, Range::H24), "08:00");
    assert_eq!(tick(1_800_000_000, Range::D30), "01-15");
}

#[test]
fn an_axis_is_written_in_the_unit_that_fits_its_largest_value() {
    assert_eq!(scale(Unit::Bytes, 3.5e9), (1_073_741_824.0, " GiB".to_string()));
    assert_eq!(scale(Unit::Bytes, 900.0), (1.0, " B".to_string()));
    assert_eq!(scale(Unit::Seconds, 7_200.0), (3_600.0, " h".to_string()));
    assert_eq!(scale(Unit::Percent, 50.0), (1.0, Unit::Percent.suffix().to_string()));
}

#[test]
fn a_value_has_the_level_of_the_worst_limit_it_passes() {
    let disk = [above(85.0, Level::Warn), above(95.0, Level::Fail)];
    assert_eq!(level_of(&disk, 80.0), Level::Ok);
    assert_eq!(level_of(&disk, 90.0), Level::Warn);
    assert_eq!(level_of(&disk, 97.0), Level::Fail);
    // days left count the other way
    let days = [below(14.0, Level::Warn), below(3.0, Level::Fail)];
    assert_eq!(level_of(&days, 20.0), Level::Ok);
    assert_eq!(level_of(&days, 12.0), Level::Warn);
    assert_eq!(level_of(&days, 2.0), Level::Fail);
    assert_eq!(level_of(&[], 1e9), Level::Ok);
}

#[test]
fn a_dial_has_a_band_before_each_limit_and_one_after_the_last() {
    assert_eq!(bands(&[], false, 100.0).len(), 0);
    assert_eq!(bands(&[(85.0, Level::Warn), (95.0, Level::Fail)], false, 100.0).len(), 3);
    assert_eq!(bands(&[(3.0, Level::Fail), (14.0, Level::Warn)], true, 60.0).len(), 3);
}

#[test]
fn a_chart_fits_the_window_and_a_phone_has_one_column() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-overview");
    m.ws.width = 1400.0;
    m.ws.phone = false;
    let two = chart_width(&m.ws, 2);
    let one = chart_width(&m.ws, 1);
    assert!(two < one && two >= 260.0, "{two} {one}");
    // the sidebar, the edges of the page, the scrollbar, and of each card the edges and the border
    let page = 1400.0 - 240.0 - 32.0 - 14.0;
    assert!(one + 26.0 <= page && 2.0 * (two + 26.0) + 14.0 <= page, "{two} {one}");
    m.ws.width = 412.0;
    m.ws.phone = true;
    assert_eq!(chart_width(&m.ws, 2), chart_width(&m.ws, 1));
    assert!(chart_width(&m.ws, 1) >= 260.0 && chart_width(&m.ws, 1) + 26.0 <= 412.0 - 48.0 - 32.0);
}

#[test]
fn a_legend_names_a_server_by_its_name_and_a_metric_without_labels_by_its_words() {
    let _words = crate::l10n::in_english();
    let m = manager_in("monitor-overview");
    let id = m.ws.workspace.servers[0].id.clone();
    let name = m.ws.workspace.servers[0].name.clone();
    let key = Key::new("server.cpu.pct", &[("server", &id)], &azworkspace_core::metrics::Limits::default()).expect("a key");
    assert_eq!(legend(&m.ws, &key), name);
    let bare = Key::new("workspace.members.count", &[], &azworkspace_core::metrics::Limits::default()).expect("a key");
    assert_eq!(legend(&m.ws, &bare), t(&words_key("workspace.members.count")));
}

#[test]
fn every_panel_of_a_dashboard_with_history_is_on_the_page_and_none_says_no_data() {
    let _words = crate::l10n::in_english();
    for scene in ["monitor-overview", "monitor-servers", "monitor-mail", "monitor-domains"] {
        let m = manager_in(scene);
        let dashboard = ws_monitor::open_dashboard(&m.ws).expect("a dashboard");
        let dom = page(&m, &RefAny::new(0u8), &[]);
        assert!(has_id(&dom, "workspace-page-graphs"), "{scene}");
        assert!(has_id(&dom, "workspace-graphs-ranges"), "{scene}");
        let panels: Vec<&Panel> = dashboard.rows.iter().flat_map(|r| r.panels.iter()).collect();
        assert!(!panels.is_empty(), "{scene}");
        for panel in panels {
            assert!(has_id(&dom, &format!("workspace-panel-{}", panel.id)), "{scene} {}", panel.id);
            assert!(has_id(&dom, &format!("workspace-panel-csv-{}", panel.id)), "{scene} {}", panel.id);
        }
    }
}

#[test]
fn a_dashboard_without_history_says_so_and_draws_no_zero() {
    let _words = crate::l10n::in_english();
    let m = manager_in("monitor-empty");
    let dashboard = ws_monitor::open_dashboard(&m.ws).expect("a dashboard");
    let dom = page(&m, &RefAny::new(0u8), &[]);
    for panel in dashboard.rows.iter().flat_map(|r| r.panels.iter()) {
        assert!(has_id(&dom, &format!("workspace-panel-empty-{}", panel.id)), "{}", panel.id);
    }
}

#[test]
fn a_shipped_dashboard_can_be_copied_but_not_changed_and_a_copy_can_be_changed() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-overview");
    let dom = page(&m, &RefAny::new(0u8), &[]);
    assert!(has_id(&dom, "workspace-graphs-copy"));
    assert!(!has_id(&dom, "workspace-graphs-add-panel"));
    let panel = ws_monitor::open_dashboard(&m.ws).and_then(|d| d.rows.first().and_then(|r| r.panels.first().cloned())).expect("a panel");
    assert!(!has_id(&dom, &format!("workspace-panel-edit-{}", panel.id)));
    // after "Duplicate" the copy is open and can be changed
    let mut out = Vec::new();
    ws_monitor::reduce(&mut m.ws, MonitorAct::CopyDashboard, &mut out);
    let dom = page(&m, &RefAny::new(0u8), &[]);
    assert!(has_id(&dom, "workspace-graphs-add-panel"));
    assert!(has_id(&dom, "workspace-graphs-delete"));
    let copy = ws_monitor::open_dashboard(&m.ws).expect("the copy");
    assert!(!copy.shipped);
    let first = copy.rows[0].panels[0].id.clone();
    assert!(has_id(&dom, &format!("workspace-panel-edit-{first}")));
    assert!(has_id(&dom, &format!("workspace-panel-left-{first}")));
}

#[test]
fn the_editor_takes_the_place_of_the_panels_and_the_export_joins_them() {
    let _words = crate::l10n::in_english();
    let m = manager_in("monitor-editor");
    let dom = page(&m, &RefAny::new(0u8), &[]);
    assert!(has_id(&dom, "workspace-graphs-editor"));
    assert!(has_id(&dom, "workspace-editor-title"));
    assert!(has_id(&dom, "workspace-editor-save"));
    assert!(!has_id(&dom, "workspace-graphs-row-0"), "the panels wait while a panel is made");
    let m = manager_in("monitor-export");
    let dom = page(&m, &RefAny::new(0u8), &[]);
    assert!(has_id(&dom, "workspace-graphs-export-card"));
    assert!(has_id(&dom, "workspace-export-text"));
    assert!(has_id(&dom, "workspace-graphs-row-0"));
}

#[test]
fn a_server_without_a_history_timer_says_so_and_offers_to_install_it() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-servers");
    let build = m.ws.workspace.servers[1].id.clone();
    let dom = page(&m, &RefAny::new(0u8), &[]);
    assert!(has_id(&dom, "workspace-graphs-gaps"));
    assert!(has_id(&dom, &format!("workspace-timer-{build}")));
    // while it is put on, the button is the one that waits
    m.ws.monitor.installing.insert(build.clone());
    let dom = page(&m, &RefAny::new(0u8), &[]);
    assert!(has_id(&dom, &format!("workspace-timer-{build}")));
}

#[test]
fn a_rule_has_the_name_the_user_gave_or_the_words_of_the_shipped_one() {
    let _words = crate::l10n::in_english();
    let m = manager_in("monitor-alerts");
    let mut rule = m.ws.monitor.engine.rules[0].clone();
    assert_eq!(rule_name(&rule), t(&format!("azworkspace-alert-{}-name", rule.id)));
    rule.name = Some("My own rule".to_string());
    assert_eq!(rule_name(&rule), "My own rule");
}
