//! The shipped dashboards: every panel asks for a metric that exists and that a source gives.

use std::collections::BTreeSet;

use azlin_metrics::{model::info, Kind, Range};

use super::{
    dashboard::{Dashboard, PanelKind, Title},
    defaults::{shipped, shipped_by_id, IDS},
    saved::{check_shape, validate_panel},
};

#[test]
fn there_is_one_dashboard_for_each_part_in_the_order_of_the_chips() {
    let ids: Vec<String> = shipped().into_iter().map(|d| d.id).collect();
    assert_eq!(ids, IDS);
    for id in ["overview", "servers", "mail", "drive", "domains", "pages", "runners", "storage"] {
        assert!(shipped_by_id(id).is_some(), "{id}");
    }
    assert!(shipped_by_id("user-1").is_none());
}

#[test]
fn every_panel_asks_for_a_metric_of_the_catalog_and_has_an_id_that_is_unique_in_its_dashboard() {
    for d in shipped() {
        assert!(d.shipped);
        assert!(!d.rows.is_empty(), "{}", d.id);
        let mut ids = BTreeSet::new();
        for row in &d.rows {
            assert!(!row.panels.is_empty() && row.panels.len() <= 4, "{}", d.id);
            for p in &row.panels {
                assert!(info(&p.query.name).is_some(), "{}: {} is not in the catalog", d.id, p.query.name);
                assert!(ids.insert(p.id.clone()), "{}: {} twice", d.id, p.id);
                assert!(validate_panel(p).is_ok(), "{}/{}", d.id, p.id);
            }
        }
        assert!(check_shape(&d).is_ok(), "{}", d.id);
    }
}

#[test]
fn a_state_is_drawn_as_a_timeline_and_a_timeline_is_only_for_states() {
    for d in shipped() {
        for p in d.rows.iter().flat_map(|r| &r.panels) {
            let kind = info(&p.query.name).unwrap().kind;
            assert_eq!(p.kind == PanelKind::StateTimeline, kind == Kind::State, "{}/{}", d.id, p.id);
        }
    }
}

#[test]
fn a_counter_is_drawn_as_a_rate_never_as_its_total() {
    for d in shipped() {
        for p in d.rows.iter().flat_map(|r| &r.panels) {
            if info(&p.query.name).unwrap().kind == Kind::Counter {
                assert_eq!(p.query.agg, azlin_metrics::Agg::Rate, "{}/{}", d.id, p.id);
            }
        }
    }
}

#[test]
fn a_gauge_panel_has_bands_and_a_stat_panel_none_needed_and_the_titles_are_keys() {
    for d in shipped() {
        assert!(matches!(&d.title, Title::Key(k) if k == &format!("azworkspace-dash-{}", d.id)));
        for p in d.rows.iter().flat_map(|r| &r.panels) {
            assert!(matches!(&p.title, Title::Key(k) if k.starts_with("azworkspace-")), "{}/{}", d.id, p.id);
            if p.kind == PanelKind::Gauge && !matches!(p.query.name.as_str(), "mail.cert.days" | "pages.cert.days" | "domain.expiry.days") {
                assert!(!p.thresholds.is_empty(), "{}/{}", d.id, p.id);
            }
        }
    }
}

#[test]
fn a_certificate_has_its_limits_below_the_value_a_disk_above_it() {
    let mail = shipped_by_id("mail").unwrap();
    let cert = mail.panel("cert").unwrap();
    assert!(cert.thresholds.iter().all(|t| t.below));
    let servers = shipped_by_id("servers").unwrap();
    assert!(servers.panel("disk").unwrap().thresholds.iter().all(|t| !t.below));
    assert_eq!(cert.unit(), azlin_metrics::Unit::Days);
}

#[test]
fn the_ranges_of_the_panels_are_ones_the_query_has() {
    for d in shipped() {
        for p in d.rows.iter().flat_map(|r| &r.panels) {
            assert!(Range::ALL.contains(&p.query.range));
        }
    }
}

#[test]
fn a_dashboard_round_trips_through_json() {
    for d in shipped() {
        let json = serde_json::to_string(&d).unwrap();
        let back: Dashboard = serde_json::from_str(&json).unwrap();
        assert_eq!(back, d);
    }
}

#[test]
fn the_kinds_have_codes_icons_and_words() {
    for kind in PanelKind::ALL {
        assert_eq!(PanelKind::from_code(kind.code()), Some(kind));
        assert!(!kind.icon().is_empty());
        assert!(kind.words_key().starts_with("azworkspace-panel-kind-"));
    }
    assert_eq!(PanelKind::from_code("pie"), None);
}
