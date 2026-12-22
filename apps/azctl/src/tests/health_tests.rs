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
    let _words = crate::l10n::in_english();
    assert_eq!(
        compacting_words(compacting.compaction.as_ref().unwrap()),
        "Being cleaned up: 42 %, its data is read from the other disks meanwhile"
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
    assert_eq!(
        keys,
        vec![
            REPAIR_KEY.to_string(),
            SMART_KEY.to_string(),
            INPUTS_KEY.to_string()
        ]
    );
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

/// Whether the kernel is current costs one request to kernel.org and one to the CVE feed: the
/// page asks when it opens and keeps the answer a day.
#[test]
fn the_page_reads_the_pinned_inputs_and_keeps_them_a_day() {
    let all = Page::Health.fetches(&Filters::default());
    let inputs = all.iter().find(|x| x.key == INPUTS_KEY).unwrap();
    assert_eq!(inputs.args, ["build", "check-inputs", "--all"]);
    assert_eq!(crate::pages::max_age(INPUTS_KEY), 86_400);
    assert_eq!(crate::pages::max_age(REPAIR_KEY), crate::pages::STALE_SECS);
    let slot = crate::pages::Slot { fetched_at: Some(100), ..Default::default() };
    assert!(!slot.stale_after(100 + 3600, 86_400), "an hour old: kept");
    assert!(slot.stale_after(101 + 86_400, 86_400), "a day old: asked again");
}

/// A kernel behind its series or out of support is a red row, each announced CVE in a file we
/// compile a red row naming the files, an input behind an amber one.
#[test]
fn the_inputs_read_into_rows_with_the_kernel_red_when_behind() {
    let _words = crate::l10n::in_english();
    let HealthDoc::Inputs(d) = health_doc(fixture!("build-check-inputs.json")) else {
        panic!("check-inputs reads into the inputs");
    };
    let rows = input_rows(&d);
    let kernel = &rows[0];
    assert_eq!((kernel.what.as_str(), kernel.level), ("kernel", "red"));
    assert_eq!((kernel.pinned.as_str(), kernel.latest.as_str()), ("7.2.12", "7.2.13"));
    let cve = rows.iter().find(|r| r.what == "CVE-2026-40123").unwrap();
    assert_eq!(cve.level, "red");
    assert!(cve.detail.contains("net/ipv4/tcp_input.c"), "{}", cve.detail);
    let rust = rows.iter().find(|r| r.what == "rust").unwrap();
    assert_eq!((rust.level, rust.latest.as_str()), ("amber", "1.99.2"));
    let sqld = rows.iter().find(|r| r.what == "sqld").unwrap();
    assert_eq!((sqld.level, sqld.latest.as_str()), ("green", "unknown"));
    // current and supported: green; out of support though current: red
    let mut ok = d.clone();
    ok.kernel_update = false;
    ok.kernel_latest = Some("7.2.12".into());
    assert_eq!(input_rows(&ok)[0].level, "green");
    ok.kernel_series_eol = true;
    let eol = &input_rows(&ok)[0];
    assert_eq!(eol.level, "red");
    assert!(eol.detail.contains("no longer supported"), "{}", eol.detail);
}

/// A kernel behind its series says what is newer and what follows, never a command to type: the
/// daily job opens the bump's pull request.
#[test]
fn a_kernel_behind_its_series_names_no_command() {
    let _words = crate::l10n::in_english();
    let HealthDoc::Inputs(d) = health_doc(fixture!("build-check-inputs.json")) else {
        panic!("check-inputs reads into the inputs");
    };
    let kernel = &input_rows(&d)[0];
    assert_eq!(kernel.level, "red");
    assert!(kernel.detail.contains("7.2.13"), "{}", kernel.detail);
    assert!(!kernel.detail.contains("azctl") && !kernel.detail.contains('`'), "{}", kernel.detail);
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
    assert_eq!(repair_args("now", "4h"), vec!["repair", "now"]);
    assert_eq!(repair_args("pause", "12h"), vec!["repair", "pause", "--for", "12h"]);
    assert_eq!(repair_args("resume", "4h"), vec!["repair", "resume"]);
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
        pending: Some(3),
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

/// The data-safety rows count the groups by the pieces they still have, in words built from the
/// chunk's shape (all pieces, each count of missing ones with whether a spare is left,
/// unreadable), never "6 of 6" written into the resources.
#[test]
fn the_data_safety_rows_say_how_many_pieces_are_missing_and_whether_a_spare_is_left() {
    let _words = crate::l10n::in_english();
    let h = Histogram { pgs: vec![0, 0, 0, 0, 1, 3, 16_381] };
    let rows = group_rows(&h, 0, "-".to_string());
    let words: Vec<(&str, &str)> = rows.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(
        words,
        vec![
            ("All 6 pieces", "16,381"),
            ("1 piece missing (still safe)", "3"),
            ("2 pieces missing (no spare left)", "1"),
            ("Unreadable (fewer than 4)", "0"),
            ("Chunks lost here", "0"),
            ("No spare left since", "-"),
        ]
    );
}
