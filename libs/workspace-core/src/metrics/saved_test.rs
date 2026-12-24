//! What the workspace file keeps of the monitor, and the edits of the user's dashboards.

use azlin_metrics::{Query, Range};

use super::{
    dashboard::{Panel, PanelKind, Title},
    num::Num,
    saved::{Monitor, Move, Settings, Spot, LIMITS},
};
use crate::{
    admin_model::{load, sample, save},
    limits::Limits,
    metrics::testkit::NOW,
};

fn panel(metric: &str) -> Panel {
    Panel { id: String::new(), title: Title::Text(metric.to_string()), query: Query::of(metric, Range::H6), kind: PanelKind::Line, thresholds: Vec::new(), unit: None }
}

fn ids(m: &Monitor, dash: &str) -> Vec<Vec<String>> {
    m.dashboard(dash).unwrap().rows.iter().map(|r| r.panels.iter().map(|p| p.title_text()).collect()).collect()
}

impl Panel {
    fn title_text(&self) -> String {
        match &self.title {
            Title::Text(t) | Title::Key(t) => t.clone(),
        }
    }
}

#[test]
fn a_monitor_that_holds_nothing_is_left_out_of_the_workspace_file() {
    let json = serde_json::to_string(&sample()).unwrap();
    assert!(!json.contains("monitor"), "an old file stays as it was");
    let mut w = sample();
    w.monitor.add_dashboard("Mine").unwrap();
    assert!(serde_json::to_string(&w).unwrap().contains("monitor"));
    assert!(Monitor::default().is_default());
}

#[test]
fn a_workspace_file_without_the_part_loads_with_the_defaults() {
    let json = serde_json::to_string(&sample()).unwrap();
    let back: crate::admin_model::Workspace = serde_json::from_str(&json).unwrap();
    assert_eq!(back.monitor, Monitor::default());
}

#[test]
fn the_part_is_saved_and_loaded_with_the_workspace() {
    let dir = azul_storage::testing::TempDir::new("monitor-save");
    let mut w = sample();
    let id = w.monitor.add_dashboard("Mine").unwrap();
    w.monitor.add_panel(&id, None, panel("server.cpu.pct")).unwrap();
    w.monitor.settings.refresh_seconds = 10;
    w.monitor.set_rule_enabled("disk-85", false);
    save(dir.path(), &w, &Limits::default()).unwrap();
    let loaded = load(dir.path(), &Limits::default()).unwrap();
    assert!(loaded.notice.is_none());
    assert_eq!(loaded.workspace.monitor, w.monitor);
    assert_eq!(loaded.workspace.monitor.settings.refresh_seconds, 10);
}

#[test]
fn a_shipped_dashboard_cannot_be_changed_but_can_be_copied() {
    let mut m = Monitor::default();
    for (name, result) in [
        ("rename", m.rename("servers", "x").is_err()),
        ("delete", m.delete("servers").is_err()),
        ("add", m.add_panel("servers", None, panel("server.cpu.pct")).is_err()),
        ("edit", m.edit_panel("servers", panel("server.cpu.pct")).is_err()),
        ("move", m.move_panel("servers", "cpu", Move::Up).is_err()),
        ("delete panel", m.delete_panel("servers", "cpu").is_err()),
    ] {
        assert!(result, "{name}");
    }
    let copy = m.duplicate("servers", "My servers").unwrap();
    assert!(!m.dashboard(&copy).unwrap().shipped);
    assert_eq!(m.dashboard(&copy).unwrap().rows.len(), m.dashboard("servers").unwrap().rows.len());
    // the copy can be changed
    let first = m.dashboard(&copy).unwrap().rows[0].panels[0].id.clone();
    m.delete_panel(&copy, &first).unwrap();
    assert_ne!(m.dashboard(&copy).unwrap().panel_count(), m.dashboard("servers").unwrap().panel_count());
    assert_eq!(m.all_dashboards().len(), 9);
}

#[test]
fn panels_are_added_edited_duplicated_moved_and_deleted() {
    let mut m = Monitor::default();
    let d = m.add_dashboard("  Mine  ").unwrap();
    assert_eq!(m.dashboard(&d).unwrap().title, Title::Text("Mine".to_string()));
    let a = m.add_panel(&d, None, panel("a.one")).unwrap();
    let b = m.add_panel(&d, Some(0), panel("b.two")).unwrap();
    let c = m.add_panel(&d, None, panel("c.three")).unwrap();
    assert_eq!(ids(&m, &d), vec![vec!["a.one", "b.two"], vec!["c.three"]]);
    // edit
    let mut edited = m.dashboard(&d).unwrap().panel(&b).unwrap().clone();
    edited.kind = PanelKind::Bar;
    edited.thresholds = vec![super::dashboard::Threshold { value: Num::of(5.0), level: crate::checks::Level::Warn, below: false }];
    m.edit_panel(&d, edited.clone()).unwrap();
    assert_eq!(m.dashboard(&d).unwrap().panel(&b).unwrap(), &edited);
    // duplicate: next to the original
    let copy = m.duplicate_panel(&d, &a).unwrap();
    assert_eq!(ids(&m, &d)[0], vec!["a.one", "a.one", "b.two"]);
    assert_ne!(copy, a);
    // move right/left within the row
    m.move_panel(&d, &a, Move::Right).unwrap();
    assert_eq!(ids(&m, &d)[0], vec!["a.one", "a.one", "b.two"], "the copy was after it: the same titles");
    m.move_panel(&d, &b, Move::Left).unwrap();
    assert_eq!(ids(&m, &d)[0], vec!["a.one", "b.two", "a.one"]);
    // a panel that is alone in its row swaps rows with the neighbour
    m.move_panel(&d, &c, Move::Up).unwrap();
    assert_eq!(ids(&m, &d)[0], vec!["c.three"]);
    // one that is not leaves its row and makes a new one above
    m.move_panel(&d, &b, Move::Up).unwrap();
    assert_eq!(ids(&m, &d), vec![vec!["c.three"], vec!["b.two"], vec!["a.one", "a.one"]]);
    m.move_panel(&d, &b, Move::Down).unwrap();
    assert_eq!(ids(&m, &d)[2], vec!["b.two"], "alone: swaps with the row below");
    // delete: an empty row goes with its last panel
    m.delete_panel(&d, &c).unwrap();
    assert_eq!(m.dashboard(&d).unwrap().rows.len(), 2);
    // no such panel
    assert_eq!(m.delete_panel(&d, "nope").unwrap_err().key, "azworkspace-monitor-no-panel");
    assert_eq!(m.delete("nope").unwrap_err().key, "azworkspace-monitor-no-dashboard");
    m.delete(&d).unwrap();
    assert!(m.dashboard(&d).is_none());
}

#[test]
fn the_caps_are_held_with_words() {
    let mut m = Monitor::default();
    for i in 0..LIMITS.dashboards {
        m.add_dashboard(&format!("d{i}")).unwrap();
    }
    assert_eq!(m.add_dashboard("one more").unwrap_err().key, "azworkspace-monitor-limit-dashboards");
    assert_eq!(m.duplicate("servers", "copy").unwrap_err().key, "azworkspace-monitor-limit-dashboards");
    let mut m = Monitor::default();
    let d = m.add_dashboard("x").unwrap();
    for _ in 0..LIMITS.panels_per_row {
        m.add_panel(&d, Some(0), panel("a.one")).unwrap();
    }
    assert_eq!(m.dashboard(&d).unwrap().rows.len(), 1);
    m.add_panel(&d, Some(0), panel("a.one")).unwrap();
    assert_eq!(m.dashboard(&d).unwrap().rows.len(), 2, "a full row makes a new one");
    assert_eq!(m.add_dashboard("").unwrap_err().key, "azworkspace-monitor-title-empty");
    assert_eq!(m.add_dashboard(&"x".repeat(LIMITS.title_chars + 1)).unwrap_err().key, "azworkspace-monitor-limit-title");
    assert_eq!(m.add_panel(&d, None, panel("bad name!")).unwrap_err().key, "azworkspace-monitor-metric-invalid");
    let mut many = panel("a.one");
    many.thresholds = vec![super::dashboard::Threshold { value: Num::of(1.0), level: crate::checks::Level::Warn, below: false }; LIMITS.thresholds + 1];
    assert_eq!(m.add_panel(&d, None, many).unwrap_err().key, "azworkspace-monitor-limit-thresholds");
}

#[test]
fn rules_are_the_shipped_ones_with_the_off_ones_marked_and_the_users_own() {
    let mut m = Monitor::default();
    let all = m.rules();
    assert!(all.iter().all(|r| r.enabled));
    m.set_rule_enabled("disk-85", false);
    assert!(!m.rules().iter().find(|r| r.id == "disk-85").unwrap().enabled);
    m.set_rule_enabled("disk-85", true);
    assert!(m.off.is_empty());
    m.set_rule_enabled("nothing", false);
    assert!(m.off.is_empty(), "only a shipped rule can be turned off here");
}

#[test]
fn the_settings_are_brought_into_their_bounds_and_say_which() {
    let s = Settings { raw_keep: 10, ..Settings::default() };
    let (r, moved) = s.retention();
    assert_eq!(r.raw_keep, azlin_metrics::retention::KEEP_BOUNDS[0].0);
    assert_eq!(moved, vec!["raw"]);
    let (same, none) = Settings::default().retention();
    assert_eq!(same, azlin_metrics::Retention::default());
    assert!(none.is_empty());
    assert_eq!(Settings::default().refresh_seconds, 30);
    assert!(Settings::default().tell, "an alert is told until the person says no");
    let _ = NOW;
}

#[test]
fn a_dashboard_that_was_imported_gets_new_ids_and_stays_the_users() {
    let mut m = Monitor::default();
    let mut d = super::defaults::shipped_by_id("servers").unwrap();
    d.shipped = true;
    let id = m.add_imported(d).unwrap();
    let got = m.dashboard(&id).unwrap();
    assert!(!got.shipped && id.starts_with("user-"));
    let ids: Vec<&str> = got.rows.iter().flat_map(|r| r.panels.iter().map(|p| p.id.as_str())).collect();
    assert!(ids.iter().all(|i| i.starts_with("p-")), "{ids:?}");
}

/// A dashboard of the user's with the rows "a.one b.two" and "c.three".
fn two_rows() -> (Monitor, String, Vec<String>) {
    let mut m = Monitor::default();
    let d = m.add_dashboard("Mine").unwrap();
    let a = m.add_panel(&d, None, panel("a.one")).unwrap();
    let b = m.add_panel(&d, Some(0), panel("b.two")).unwrap();
    let c = m.add_panel(&d, None, panel("c.three")).unwrap();
    (m, d, vec![a, b, c])
}

#[test]
fn a_panel_is_put_down_before_or_after_another_or_in_a_row_of_its_own() {
    let (mut m, d, p) = two_rows();
    m.place_panel(&d, &p[0], &Spot::After(p[1].clone())).unwrap();
    assert_eq!(ids(&m, &d), vec![vec!["b.two", "a.one"], vec!["c.three"]]);
    m.place_panel(&d, &p[2], &Spot::Before(p[1].clone())).unwrap();
    assert_eq!(ids(&m, &d), vec![vec!["c.three", "b.two", "a.one"]], "the row that is empty goes");
    m.place_panel(&d, &p[0], &Spot::Row(0)).unwrap();
    assert_eq!(ids(&m, &d), vec![vec!["a.one"], vec!["c.three", "b.two"]]);
    m.place_panel(&d, &p[0], &Spot::Row(99)).unwrap();
    assert_eq!(ids(&m, &d), vec![vec!["c.three", "b.two"], vec!["a.one"]], "behind the last row");
    // onto itself: nothing happens
    m.place_panel(&d, &p[1], &Spot::Before(p[1].clone())).unwrap();
    assert_eq!(ids(&m, &d), vec![vec!["c.three", "b.two"], vec!["a.one"]]);
    assert_eq!(m.place_panel(&d, "nope", &Spot::Row(0)).unwrap_err().key, "azworkspace-monitor-no-panel");
    assert_eq!(m.place_panel(&d, &p[1], &Spot::After("nope".to_string())).unwrap_err().key, "azworkspace-monitor-no-panel");
    assert_eq!(ids(&m, &d), vec![vec!["c.three", "b.two"], vec!["a.one"]], "a refused move takes nothing away");
}

#[test]
fn a_full_row_takes_no_more_panels() {
    let (mut m, d, p) = two_rows();
    for name in ["d.four", "e.five"] {
        m.add_panel(&d, Some(0), panel(name)).unwrap();
    }
    assert_eq!(m.place_panel(&d, &p[2], &Spot::After(p[0].clone())).unwrap_err().key, "azworkspace-monitor-limit-panels-row");
    assert_eq!(ids(&m, &d).iter().map(Vec::len).sum::<usize>(), 5);
}

#[test]
fn whoever_changes_a_shipped_dashboard_gets_a_copy_and_a_second_change_goes_to_the_same() {
    let mut m = Monitor::default();
    let own = m.own_copy("servers", "Servers (customized)").unwrap();
    let copy = m.dashboard(&own).unwrap();
    assert!(!copy.shipped);
    assert_eq!(copy.from.as_deref(), Some("servers"));
    assert_eq!(copy.rows, m.dashboard("servers").unwrap().rows, "the panels keep their ids");
    assert_eq!(m.own_copy(&own, "whatever").unwrap(), own);
    // another one of the same name gets a number
    let second = m.own_copy("servers", "Servers (customized)").unwrap();
    assert_eq!(m.dashboard(&second).unwrap().title, Title::Text("Servers (customized) 2".to_string()));
    let third = m.duplicate(&own, "Third").unwrap();
    assert_eq!(m.dashboard(&third).unwrap().from.as_deref(), Some("servers"), "a copy of a copy is still of the same");
}
