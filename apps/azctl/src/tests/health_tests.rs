//! The Health page's documents, read from the fixtures the fake azctl answers with, what it
//! fetches and when, and what its buttons run. No azul types.

use super::*;
use crate::model::{parse, Body, DiskHealth, Parsed};
use crate::pages::{Filters, Page};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../fixtures/", $name))
    };
}

fn health_doc(text: &str) -> HealthDoc {
    match parse(text, Some(0)) {
        Parsed::Doc(d) => match d.body {
            Body::Health(b) => *b,
            other => panic!("not the page's document: {other:?}"),
        },
        other => panic!("not a document: {other:?}"),
    }
}

#[test]
fn the_check_reads_into_its_verdict_rows_and_the_nodes_samples() {
    let HealthDoc::Check(d) = health_doc(fixture!("check.json")) else {
        panic!("check reads into the check");
    };
    assert_eq!(d.verdict, "amber");
    assert_eq!(d.epoch, Some(3));
    let maintenance = d.rows.iter().find(|r| r.id == "maintenance").unwrap();
    assert!(maintenance
        .title
        .contains("42 % - temporarily read via parity"));
    assert_eq!(d.histogram.at(6), 16_381);
    assert_eq!(d.histogram.at(5), 3);
    assert_eq!(d.histogram.below(6), 3);
    assert_eq!(d.nodes[0].chunks.len(), 20);
    assert_eq!(d.nodes[0].chunks[0].shards.len(), 6);
}

#[test]
fn the_repair_status_reads_into_the_backlog_and_each_disk_s_line() {
    let HealthDoc::Repair(d) = health_doc(fixture!("repair-status.json")) else {
        panic!("repair status reads into the repair document");
    };
    assert_eq!(d.backlog.get("degraded"), Some(&3));
    assert_eq!(d.eta_secs, Some(60));
    let h = d.nodes[0].health.as_ref().unwrap();
    assert_eq!(h.disks.len(), 12);
    let compacting = h
        .disks
        .iter()
        .find(|x| x.condition == "compacting")
        .unwrap();
    crate::l10n::in_english();
    assert_eq!(
        compacting_words(compacting.compaction.as_ref().unwrap()),
        "Compacting: 42 % - temporarily read via parity"
    );
}

#[test]
fn the_page_fetches_the_check_only_when_asked() {
    let mut f = Filters::default();
    let keys: Vec<String> = Page::Health
        .fetches(&f)
        .into_iter()
        .map(|x| x.key)
        .collect();
    assert_eq!(keys, vec![REPAIR_KEY.to_string(), SMART_KEY.to_string()]);
    f.health_check = true;
    let all = Page::Health.fetches(&f);
    let check = all.iter().find(|x| x.key == CHECK_KEY).unwrap();
    assert_eq!(check.args, vec!["check".to_string()]);
    f.health_deep = true;
    let deep = Page::Health.fetches(&f);
    let check = deep.iter().find(|x| x.key == CHECK_KEY).unwrap();
    assert_eq!(check.args, vec!["check".to_string(), "--deep".to_string()]);
    assert_eq!(Page::named("health"), Some(Page::Health));
}

#[test]
fn the_buttons_run_compaction_planned_and_the_triggers_at_once() {
    let r = compact_request(5);
    assert_eq!(r.kind, crate::actions::ActionKind::DiskCompact);
    assert_eq!(r.plan_args(), vec!["disk", "compact", "5", "--dry-run"]);
    assert_eq!(r.run_args(), vec!["disk", "compact", "5", "--yes"]);
    assert_eq!(abort_args(3), vec!["disk", "compact", "3", "--abort"]);
    assert_eq!(
        scrub_args(7),
        vec!["scrub", "start", "--disk", "7", "--deep"]
    );
    assert_eq!(repair_args("now"), vec!["repair", "now"]);
    assert_eq!(repair_args("pause"), vec!["repair", "pause", "--for", "4h"]);
    assert_eq!(repair_args("resume"), vec!["repair", "resume"]);
}

fn line(condition: &str, findings: u64, rebuilding: u32) -> DiskLine {
    DiskLine {
        disk: 1,
        label: "azlin-data1".into(),
        condition: condition.into(),
        findings,
        rebuilding_pgs: rebuilding,
        ..DiskLine::default()
    }
}

#[test]
fn the_suspect_disks_come_first() {
    let smart_bad = DiskHealth {
        state: "ok".into(),
        pending: 3,
        ..DiskHealth::default()
    };
    let order = [
        suspicion(&line("failed", 0, 0), None),
        suspicion(&line("missing", 0, 0), None),
        suspicion(&line("compacting", 0, 0), None),
        suspicion(&line("in", 0, 0), Some(&smart_bad)),
        suspicion(&line("in", 2, 0), None),
        suspicion(&line("in", 0, 3), None),
        suspicion(&line("in", 0, 0), None),
    ];
    for w in order.windows(2) {
        assert!(w[0] > w[1], "{order:?}");
    }
    assert_eq!(order[6], 0, "a fine disk is not suspect");
}
