//! Where a disk stands in its life, admission on the node, and the signed `disk_states` row.

use crate::disklife::health::*;
use crate::disklife::monitor::Level;
use crate::disklife::*;
use crate::inventory::{disk_tag, DiskRole, InvDisk, SmartSummary, Verdict};
use crate::keys::Seed;
use crate::placement::DiskState;

fn facts() -> LifeFacts {
    LifeFacts::default()
}

#[test]
fn a_disk_outside_the_map_waits_for_its_burn_in_then_is_ready() {
    assert_eq!(lifecycle(&facts()), Lifecycle::Untested);
    for state in [None, Some(DiskState::New), Some(DiskState::BurnIn)] {
        let f = LifeFacts {
            map_state: state,
            ..facts()
        };
        assert_eq!(lifecycle(&f), Lifecycle::Untested);
        let f = LifeFacts {
            map_state: state,
            burnin_running: true,
            marker_ok: true,
            ..facts()
        };
        assert_eq!(
            lifecycle(&f),
            Lifecycle::BurnIn,
            "a running burn-in comes first"
        );
        let f = LifeFacts {
            map_state: state,
            burnin_failed: true,
            ..facts()
        };
        assert_eq!(lifecycle(&f), Lifecycle::BurnInFailed);
        let f = LifeFacts {
            map_state: state,
            marker_ok: true,
            ..facts()
        };
        assert_eq!(lifecycle(&f), Lifecycle::Ready);
    }
}

#[test]
fn an_in_disk_serves_turns_suspect_or_asks_for_a_drain() {
    let base = LifeFacts {
        map_state: Some(DiskState::In),
        marker_ok: true,
        live: Some(10),
        ..facts()
    };
    assert_eq!(lifecycle(&base), Lifecycle::Serving);
    for (level, want) in [
        (Some(Level::Ok), Lifecycle::Serving),
        (Some(Level::Suspect), Lifecycle::Suspect),
        (Some(Level::Drain), Lifecycle::DrainAdvised),
        (Some(Level::OutNow), Lifecycle::DrainAdvised),
    ] {
        let f = LifeFacts {
            level,
            ..base.clone()
        };
        assert_eq!(lifecycle(&f), want, "{level:?}");
    }
    let f = LifeFacts {
        marker_ok: false,
        ..base
    };
    assert_eq!(
        lifecycle(&f),
        Lifecycle::Untested,
        "the map lets it in, but this node never burned it in: it takes no shards"
    );
}

#[test]
fn a_draining_disk_counts_down_and_an_out_disk_is_safe_to_pull_when_nothing_is_needed() {
    let d = |live| LifeFacts {
        map_state: Some(DiskState::Draining),
        marker_ok: true,
        live,
        ..facts()
    };
    assert_eq!(lifecycle(&d(Some(5))), Lifecycle::Draining);
    assert_eq!(lifecycle(&d(None)), Lifecycle::Draining);
    assert_eq!(lifecycle(&d(Some(0))), Lifecycle::Drained);
    let o = |live, level| LifeFacts {
        map_state: Some(DiskState::Out),
        marker_ok: true,
        live,
        level,
        ..facts()
    };
    assert_eq!(lifecycle(&o(Some(0), None)), Lifecycle::SafeToRemove);
    assert_eq!(
        lifecycle(&o(Some(3), Some(Level::OutNow))),
        Lifecycle::SafeToRemove,
        "a dead disk's shards are rebuilt from the others"
    );
    assert_eq!(
        lifecycle(&o(None, Some(Level::OutNow))),
        Lifecycle::SafeToRemove
    );
    assert_eq!(lifecycle(&o(Some(3), Some(Level::Ok))), Lifecycle::Out);
    assert_eq!(lifecycle(&o(None, None)), Lifecycle::Out);
    let rerun = LifeFacts {
        burnin_running: true,
        ..o(Some(0), None)
    };
    assert_eq!(
        lifecycle(&rerun),
        Lifecycle::BurnIn,
        "a drained disk out of the map can be burned in again"
    );
}

fn clean(hours: u64) -> SmartSummary {
    SmartSummary {
        readable: true,
        passed: Some(true),
        reallocated: Some(0),
        pending: Some(0),
        uncorrectable: Some(0),
        offline_uncorrectable: Some(0),
        command_timeouts: Some(0),
        crc_errors: Some(0),
        temp_c: Some(34),
        power_on_hours: Some(hours),
    }
}

fn disk(smart: Option<SmartSummary>) -> InvDisk {
    InvDisk {
        tag: disk_tag(&Seed([1; 32]), "ZL2ABC12"),
        dev: "sdc".into(),
        model: "WDC WUH721816ALE6L4".into(),
        firmware: "PCGNW232".into(),
        size_bytes: 16_000_000_000_000,
        rotational: true,
        zoned: "none".into(),
        transport: "sata".into(),
        raid_virtual: false,
        trim: Some(false),
        smart,
        role: DiskRole::Data,
    }
}

fn health(smart: SmartSummary) -> DiskHealth {
    DiskHealth {
        label: "azlin-data2".into(),
        dev: "sdc".into(),
        at: 1000,
        protocol: Protocol::Ata,
        smart,
        identity: Some(Identity {
            model: "WDC WUH721816ALE6L4".into(),
            firmware: "PCGNW232".into(),
            trim: false,
            rpm: Some(7200),
            zoned: "none".into(),
        }),
        tests: SelfTests::default(),
        predicts_failure: false,
        error: None,
    }
}

fn refused_for(v: Verdict, words: &str) {
    match v {
        Verdict::Refuse { why } => assert!(why.contains(words), "{why:?} does not say {words:?}"),
        other => panic!("{other:?}: should be refused for {words:?}"),
    }
}

#[test]
fn the_node_admits_a_clean_enterprise_disk_by_its_own_smart_reading() {
    let h = health(clean(20_000));
    assert_eq!(
        admit_on_node(&disk(Some(clean(20_000))), Some(&h), false),
        Verdict::Admit {
            weight_milli: crate::inventory::age_weight_milli(20_000)
        }
    );
    // s3d could not read SMART itself (no CAP_SYS_RAWIO): init's reading counts
    assert!(matches!(
        admit_on_node(&disk(None), Some(&h), false),
        Verdict::Admit { .. }
    ));
    // init's reading wins over an older clean report
    let mut bad = clean(20_000);
    bad.pending = Some(3);
    refused_for(
        admit_on_node(&disk(Some(clean(20_000))), Some(&health(bad)), false),
        "pending",
    );
    assert_eq!(
        admit_on_node(&disk(None), None, true),
        Verdict::Admit { weight_milli: 1000 }
    );
}

#[test]
fn the_node_refuses_what_only_it_can_see() {
    let mut h = health(clean(100));
    h.identity.as_mut().unwrap().zoned = "device-managed".into();
    refused_for(admit_on_node(&disk(None), Some(&h), false), "zoned");
    let mut h = health(clean(100));
    h.identity.as_mut().unwrap().trim = true;
    refused_for(admit_on_node(&disk(None), Some(&h), false), "TRIM");
    let mut h = health(clean(100));
    h.tests.log = vec![TestEntry {
        kind: Some(TestKind::Long),
        outcome: TestOutcome::Failed,
        power_on_hours: 90,
        failing_lba: Some(123),
    }];
    refused_for(admit_on_node(&disk(None), Some(&h), false), "self-test");
    let mut h = health(clean(100));
    h.predicts_failure = true;
    refused_for(admit_on_node(&disk(None), Some(&h), false), "predicts");
    // the inventory's own refusals still hold
    let mut d = disk(None);
    d.model = "WDC WD40EFAX-68JH4N1".into();
    refused_for(admit_on_node(&d, Some(&health(clean(100))), false), "SMR");
    refused_for(admit_on_node(&disk(None), None, false), "SMART");
}

#[test]
fn the_self_test_log_finds_failures_and_the_test_a_burn_in_started() {
    let entry = |kind, outcome, h| TestEntry {
        kind: Some(kind),
        outcome,
        power_on_hours: h,
        failing_lba: None,
    };
    let t = SelfTests {
        running: false,
        remaining_pct: None,
        log: vec![
            entry(TestKind::Long, TestOutcome::Running, 510),
            entry(TestKind::Long, TestOutcome::Passed, 500),
            entry(TestKind::Short, TestOutcome::Passed, 480),
            entry(TestKind::Long, TestOutcome::Aborted, 300),
        ],
    };
    assert!(!t.any_failed(), "aborted is not failed");
    assert_eq!(
        t.finished_since(TestKind::Long, 450)
            .map(|e| e.power_on_hours),
        Some(500)
    );
    assert_eq!(
        t.finished_since(TestKind::Short, 490)
            .map(|e| e.power_on_hours),
        None
    );
    assert_eq!(
        t.finished_since(TestKind::Long, 0)
            .map(|e| e.power_on_hours),
        Some(500),
        "a running test has not finished"
    );
    let mut f = t.clone();
    f.log.push(entry(TestKind::Short, TestOutcome::Failed, 200));
    assert!(f.any_failed());
}

fn row(seed: &Seed) -> DiskRow {
    DiskRow {
        node_id: 7,
        tag: disk_tag(seed, "ZL2ABC12"),
        label: "azlin-data2".into(),
        dev: "sdc".into(),
        slot: "Slot 03".into(),
        map_disk: Some(12),
        map_state: Some(DiskState::Out),
        lifecycle: Lifecycle::SafeToRemove,
        burnin: None,
        health: Some(health(clean(100))),
        assessment: None,
        live: Some(0),
        live_bytes: Some(crate::units::ByteSize::ZERO),
        updated_at: 5000,
    }
}

#[test]
fn a_disk_states_row_counts_only_with_its_nodes_signature() {
    let seed = Seed([7; 32]);
    let pk = seed.public_keys().0;
    let r = row(&seed);
    let s = r.sign(&seed).unwrap();
    assert_eq!(s.lifecycle, "safe-to-remove");
    assert!(!s.body.contains("ZL2ABC12"), "no serial in the clear");
    assert_eq!(s.verify(&pk), Ok(r.clone()));
    assert!(s.verify(&Seed([8; 32]).public_keys().0).is_err());
    let mut t = s.clone();
    t.body = t.body.replace("Slot 03", "Slot 04");
    assert!(t.verify(&pk).is_err(), "a changed body");
    // a body for another disk, signed properly under the outer tag, is refused
    let other = DiskRow {
        tag: "ffffffffffffffff".into(),
        ..r
    };
    let body = serde_json::to_string(&other).unwrap();
    let sig = crate::keys::ed::sign_b64(&seed.identity(), &row_msg(7, &s.tag, 5000, &body));
    let swapped = SignedRow {
        body,
        sig,
        ..s.clone()
    };
    assert!(swapped.verify(&pk).is_err());
    let mut big = s;
    big.body = " ".repeat(MAX_ROW_BYTES.to_usize() + 1);
    assert!(big.verify(&pk).is_err());
}
