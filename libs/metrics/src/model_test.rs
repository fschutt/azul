use crate::{
    model::{info, unit_of, words_key, Key, Kind, Refusal, Sample, Unit, CATALOG},
    Limits,
};

#[test]
fn labels_are_sorted_so_the_order_does_not_matter() {
    let limits = Limits::default();
    let a = Key::new("server.disk.used.pct", &[("mount", "/"), ("server", "srv-1")], &limits).unwrap();
    let b = Key::new("server.disk.used.pct", &[("server", "srv-1"), ("mount", "/")], &limits).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.text(), "server.disk.used.pct{mount=\"/\",server=\"srv-1\"}");
}

#[test]
fn a_bad_name_or_label_is_refused_with_a_reason() {
    let limits = Limits::default();
    assert_eq!(Key::new("", &[], &limits), Err(Refusal::NameInvalid));
    assert_eq!(Key::new("Server.CPU", &[], &limits), Err(Refusal::NameInvalid));
    assert_eq!(Key::new(&"a".repeat(65), &[], &limits), Err(Refusal::NameInvalid));
    assert_eq!(Key::new("a", &[("Bad", "x")], &limits), Err(Refusal::LabelKeyInvalid));
    let long = "v".repeat(65);
    assert_eq!(Key::new("a", &[("k", long.as_str())], &limits), Err(Refusal::LabelTooLong { max: 64 }));
    assert_eq!(Key::new("a", &[("k", "line\nbreak")], &limits), Err(Refusal::LabelTooLong { max: 64 }));
}

#[test]
fn too_many_labels_are_refused() {
    let limits = Limits::default();
    let names: Vec<String> = (0..9).map(|i| format!("k{i}")).collect();
    let labels: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "v")).collect();
    assert_eq!(Key::new("a", &labels, &limits), Err(Refusal::TooManyLabels { max: 8 }));
    assert!(Key::new("a", &labels[..8], &limits).is_ok());
}

#[test]
fn a_label_can_be_added_and_replaced() {
    let limits = Limits::default();
    let key = Key::new("a", &[("mount", "/")], &limits).unwrap();
    let with = key.with_label("server", "srv-1", &limits).unwrap();
    assert_eq!(with.label("server"), Some("srv-1"));
    assert_eq!(with.with_label("server", "srv-2", &limits).unwrap().label("server"), Some("srv-2"));
    assert_eq!(with.project(&["server".to_string()]).labels.len(), 1);
}

#[test]
fn a_value_that_is_not_a_number_is_refused() {
    let limits = Limits::default();
    assert_eq!(Sample::new("a", &[], Kind::Gauge, f64::NAN, &limits), Err(Refusal::NotFinite));
    assert_eq!(Sample::new("a", &[], Kind::Gauge, f64::INFINITY, &limits), Err(Refusal::NotFinite));
    assert!(Sample::new("a", &[], Kind::Gauge, 1.5, &limits).is_ok());
}

#[test]
fn the_catalog_has_valid_unique_names() {
    let limits = Limits::default();
    let mut seen = std::collections::BTreeSet::new();
    for entry in CATALOG {
        assert!(Key::new(entry.name, &[], &limits).is_ok(), "{}", entry.name);
        assert!(seen.insert(entry.name), "twice: {}", entry.name);
    }
}

/// 0 is fine and more is a problem, so the last word says what is wrong: `pages.down` at 1 reads right, and `pages.up` at 1 would mean the opposite.
/// `watch.alert` is above 0 while an alert of a server waits for a person, `watch.silent` while the watch of a server gives no sign of life.
#[test]
fn every_state_series_is_named_for_the_problem() {
    for entry in CATALOG.iter().filter(|e| e.kind == Kind::State) {
        let last = entry.name.rsplit('.').next().unwrap();
        assert!(matches!(last, "failed" | "closed" | "needed" | "drift" | "down" | "offline" | "alert" | "silent"), "{}", entry.name);
    }
}

#[test]
fn units_and_words_keys() {
    assert_eq!(unit_of("server.disk.used.pct"), Unit::Percent);
    assert_eq!(unit_of("nonsense"), Unit::None);
    assert_eq!(info("mail.cert.days").unwrap().unit, Unit::Days);
    assert_eq!(words_key("server.disk.used.pct"), "azworkspace-metric-server-disk-used-pct");
    assert_eq!(Kind::from_code(Kind::Counter.code()), Some(Kind::Counter));
    assert_eq!(Kind::from_letter("s"), Some(Kind::State));
    assert_eq!(Kind::from_code(9), None);
}

#[test]
fn a_refusal_names_its_code_and_cap() {
    let r = Refusal::TooManySeries { max: 5 };
    assert_eq!(r.code(), "too-many-series");
    assert_eq!(r.max(), Some(5));
    assert_eq!(r.to_string(), "too-many-series (at most 5)");
    assert_eq!(Refusal::NotFinite.max(), None);
}

#[test]
fn a_value_is_written_in_the_units_a_person_reads() {
    use crate::Unit;
    assert_eq!(Unit::Percent.format(93.4), "93 %");
    assert_eq!(Unit::Percent.format(4.26), "4.3 %");
    assert_eq!(Unit::Bytes.format(512.0), "512 B");
    assert_eq!(Unit::Bytes.format(1536.0), "1.5 KiB");
    assert_eq!(Unit::Bytes.format(5.0 * 1_073_741_824.0), "5 GiB");
    assert_eq!(Unit::Seconds.format(45.0), "45 s");
    assert_eq!(Unit::Seconds.format(5400.0), "1.5 h");
    assert_eq!(Unit::Seconds.format(3.0 * 86_400.0), "3 d");
    assert_eq!(Unit::Milliseconds.format(35.0), "35 ms");
    assert_eq!(Unit::Milliseconds.format(2500.0), "2.5 s");
    assert_eq!(Unit::Days.format(13.6), "14 d");
    assert_eq!(Unit::Count.format(7.0), "7");
    assert_eq!(Unit::Ratio.format(0.42), "0.42");
    assert_eq!(Unit::None.format(-3.0), "-3");
    // no locale: always a point
    assert!(!Unit::Ratio.format(1.5).contains(','));
}
