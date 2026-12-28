use azlin_metrics::{model::CATALOG, Kind, Limits};

use super::*;

fn n(value: f64) -> Num {
    Num::of(value)
}

#[test]
fn a_condition_holds_on_its_side_of_the_number_and_not_at_it() {
    for (when, value, earlier, want) in [
        (Condition::Over(n(85.0)), 85.0, None, false),
        (Condition::Over(n(85.0)), 85.1, None, true),
        (Condition::Under(n(14.0)), 14.0, None, false),
        (Condition::Under(n(14.0)), 13.9, None, true),
        (Condition::Rises { by: n(10.0), within: 60 }, 20.0, Some(10.0), false),
        (Condition::Rises { by: n(10.0), within: 60 }, 21.0, Some(10.0), true),
        (Condition::Rises { by: n(10.0), within: 60 }, 500.0, None, false),
        (Condition::Fault(Fault::Any), 0.0, None, false),
        (Condition::Fault(Fault::Any), 1.0, None, true),
        (Condition::Fault(Fault::Broken), 1.0, None, false),
        (Condition::Fault(Fault::Broken), 2.0, None, true),
    ] {
        assert_eq!(when.holds(value, earlier), want, "{when:?} at {value}");
    }
}

#[test]
fn every_state_has_a_fault_to_ask_for_and_no_other_metric_has_one() {
    for metric in CATALOG {
        assert_eq!(faults_of(metric.name).is_empty(), metric.kind != Kind::State, "{}", metric.name);
    }
    assert!(faults_of("no.such.metric").is_empty());
}

#[test]
fn a_metric_is_about_the_thing_whose_label_it_carries() {
    for (metric, subject) in [
        ("server.cpu.pct", Subject::Server),
        ("mail.queue.length", Subject::Mail),
        ("drive.failed.files", Subject::Mail),
        ("domain.expiry.days", Subject::Domain),
        ("mail.dns.drift", Subject::Domain),
        ("pages.down", Subject::Website),
        ("runner.offline", Subject::Runner),
        ("watch.alert", Subject::Watched),
        ("storage.used.pct", Subject::Storage),
        ("workspace.members.count", Subject::Workspace),
    ] {
        assert_eq!(Subject::of(metric), subject, "{metric}");
    }
}

#[test]
fn a_scope_holds_the_things_it_names() {
    let key = |server: &str| Key::new("server.cpu.pct", &[("server", server)], &Limits::default()).unwrap();
    let only = Scope::Only(vec!["a".to_string()]);
    assert!(Scope::All.holds("server.cpu.pct", &key("b")));
    assert!(only.holds("server.cpu.pct", &key("a")) && !only.holds("server.cpu.pct", &key("b")));
    let none = Key::new("workspace.members.count", &[], &Limits::default()).unwrap();
    assert!(!only.holds("workspace.members.count", &none), "it has no name to ask for");
}
