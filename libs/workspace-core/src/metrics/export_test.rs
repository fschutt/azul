//! CSV of one panel, a dashboard as JSON and back, and the dates written without a locale.

use azlin_metrics::{query::run, Kind, Query, Range, Store, Unit};

use super::{
    dashboard::Dashboard,
    defaults::shipped_by_id,
    export::{civil, csv, dashboard_json, import_dashboard, iso, CSV_ROWS_MAX, DASHBOARD_FORMAT, IMPORT_MAX_BYTES},
    testkit::{fill, key, NOW},
};

#[test]
fn dates_are_written_in_utc_with_no_locale() {
    assert_eq!(iso(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso(86_399), "1970-01-01T23:59:59Z");
    assert_eq!(iso(951_782_400), "2000-02-29T00:00:00Z", "a leap day");
    assert_eq!(iso(NOW), "2027-01-16T00:00:00Z");
    assert_eq!(civil(NOW as i64 + 3661), (2027, 1, 16, 1, 1, 1));
    assert_eq!(civil(-1), (1969, 12, 31, 23, 59, 59));
}

#[test]
fn csv_has_a_header_and_a_row_per_point_series_after_series() {
    let mut store = Store::standard();
    for server in ["a", "b"] {
        fill(&mut store, &key("server.cpu.pct", &[("server", server)]), Kind::Gauge, NOW, 3, |m| m as f64 + 0.5);
    }
    let answer = run(&store, &Query { step: Some(60), ..Query::of("server.cpu.pct", Range::H1) }, NOW);
    let out = csv(&answer, Unit::Percent);
    let lines: Vec<&str> = out.text.split("\r\n").collect();
    assert_eq!(lines[0], "time,series,value,unit");
    assert_eq!(lines[1], "2027-01-15T23:57:00Z,\"server.cpu.pct{server=\"\"a\"\"}\",0.5,%");
    assert_eq!(out.rows, 6);
    assert!(!out.cut);
    assert_eq!(lines.len(), 8, "header, six rows and the end of the last line");
    assert!(lines[4].contains("server=\"\"b\"\""));
}

#[test]
fn a_label_that_looks_like_a_formula_is_not_one() {
    let mut store = Store::standard();
    store.push(&key("a", &[("v", "x")]), Kind::Gauge, NOW, 1.0).unwrap();
    let answer = run(&store, &Query::of("a", Range::H1), NOW);
    assert!(!csv(&answer, Unit::None).text.contains(",=") && !csv(&answer, Unit::None).text.contains(",+"));
    let mut forged = answer.clone();
    forged.lines[0].key.name = "=cmd".to_string();
    let text = csv(&forged, Unit::None).text;
    assert!(text.contains("\"'=cmd{"), "{text}");
}

#[test]
fn a_csv_stops_at_its_cap_and_says_so() {
    let mut store = Store::new(azlin_metrics::Limits { points_per_query: 3_000_000, query_series: 5, ..azlin_metrics::Limits::default() }, azlin_metrics::Retention::default());
    let k = key("a", &[]);
    for m in 0..2000u64 {
        store.push(&k, Kind::Gauge, NOW - (2000 - m) * 60, 1.0).unwrap();
    }
    let mut answer = run(&store, &Query { step: Some(60), ..Query::of("a", Range::D7) }, NOW);
    let one = answer.lines[0].clone();
    for _ in 0..120 {
        answer.lines.push(one.clone());
    }
    let out = csv(&answer, Unit::None);
    assert!(out.cut);
    assert_eq!(out.rows, CSV_ROWS_MAX);
}

#[test]
fn a_dashboard_goes_out_as_json_and_comes_back_the_users() {
    let d = shipped_by_id("mail").unwrap();
    let text = dashboard_json(&d);
    assert!(text.contains("\"azworkspace\": \"dashboard\"") && text.contains(&format!("\"format\": {DASHBOARD_FORMAT}")));
    let back = import_dashboard(&text).unwrap();
    assert!(!back.shipped);
    assert_eq!(Dashboard { shipped: true, ..back }, d);
}

#[test]
fn a_file_that_is_too_big_or_newer_or_not_a_dashboard_is_refused_with_words() {
    let d = shipped_by_id("mail").unwrap();
    let big = format!("{}{}", dashboard_json(&d), " ".repeat(IMPORT_MAX_BYTES));
    assert_eq!(import_dashboard(&big).unwrap_err().key, "azworkspace-monitor-import-too-big");
    let newer = dashboard_json(&d).replace(&format!("\"format\": {DASHBOARD_FORMAT}"), "\"format\": 99");
    assert_eq!(import_dashboard(&newer).unwrap_err().key, "azworkspace-monitor-import-newer");
    for bad in ["", "not json", "{}", "[]", r#"{"azworkspace":"other","format":1,"dashboard":{}}"#, r#"{"azworkspace":"dashboard","format":1,"dashboard":{"id":1}}"#] {
        assert_eq!(import_dashboard(bad).unwrap_err().key, "azworkspace-monitor-import-invalid", "{bad:?}");
    }
}

#[test]
fn an_import_is_held_to_the_caps_of_a_dashboard() {
    let mut d = shipped_by_id("mail").unwrap();
    d.rows[0].panels[0].query.name = "bad name!".to_string();
    assert_eq!(import_dashboard(&dashboard_json(&d)).unwrap_err().key, "azworkspace-monitor-metric-invalid");
    let mut d = shipped_by_id("mail").unwrap();
    let panel = d.rows[0].panels[0].clone();
    d.rows[0].panels = vec![panel.clone(), panel];
    assert_eq!(import_dashboard(&dashboard_json(&d)).unwrap_err().key, "azworkspace-monitor-import-invalid", "two panels with one id");
    let mut d = shipped_by_id("servers").unwrap();
    let row = d.rows[0].clone();
    d.rows = vec![row; 31];
    assert_eq!(import_dashboard(&dashboard_json(&d)).unwrap_err().key, "azworkspace-monitor-limit-rows");
    let mut d = shipped_by_id("mail").unwrap();
    let p = d.rows[0].panels[0].clone();
    d.rows[0].panels = (0..5).map(|i| super::dashboard::Panel { id: format!("p{i}"), query: Query::of("a", Range::H1), ..p.clone() }).collect();
    assert_eq!(import_dashboard(&dashboard_json(&d)).unwrap_err().key, "azworkspace-monitor-limit-panels-row");
}

#[test]
fn a_threshold_that_is_not_a_finite_number_cannot_be_read() {
    let d = shipped_by_id("servers").unwrap();
    let text = dashboard_json(&d).replace("\"value\": 90.0", "\"value\": 1e999");
    assert_eq!(import_dashboard(&text).unwrap_err().key, "azworkspace-monitor-import-invalid");
}

#[test]
fn the_words_of_a_refusal_carry_the_cap() {
    use super::words::{refusal_words, CODES};
    use azlin_metrics::Refusal;
    let w = refusal_words(&Refusal::TooManySeries { max: 2000 });
    assert_eq!((w.key.as_str(), w.get("max")), ("azworkspace-monitor-too-many-series", Some("2000")));
    assert_eq!(refusal_words(&Refusal::FileTail).key, "azworkspace-monitor-file-tail");
    assert_eq!(refusal_words(&Refusal::FileTail).get("max"), None);
    assert_eq!(CODES.len(), 14);
}
