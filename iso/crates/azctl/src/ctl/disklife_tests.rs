//! `azctl disk life` and `disk burnin`: the nodes' signed views of their disks, joined with the
//! operator's serials, say what each disk needs; a burn-in needs the serial typed.

use std::collections::BTreeMap;

use azlin_proto::disklife::burnin::{Phase, Progress};
use azlin_proto::disklife::health::{DiskHealth, Protocol};
use azlin_proto::disklife::monitor::{Assessment, Level};
use azlin_proto::disklife::{DiskRow, Lifecycle};
use azlin_proto::inventory::SmartSummary;
use azlin_proto::keys::Seed;
use azlin_proto::placement::DiskState;

use super::disklife::*;

const T0: i64 = 1_800_000_000;

fn row(lifecycle: Lifecycle, state: Option<DiskState>) -> DiskRow {
    DiskRow {
        node_id: 7,
        tag: "3333cccc4444dddd".into(),
        label: "azlin-data2".into(),
        dev: "sdc".into(),
        slot: "Slot 03".into(),
        map_disk: Some(12),
        map_state: state,
        lifecycle,
        burnin: None,
        health: Some(DiskHealth {
            label: "azlin-data2".into(),
            dev: "sdc".into(),
            at: T0,
            protocol: Protocol::Ata,
            smart: SmartSummary {
                readable: true,
                passed: Some(true),
                reallocated: Some(1),
                pending: Some(2),
                temp_c: Some(39),
                power_on_hours: Some(31_000),
                ..SmartSummary::default()
            },
            ..DiskHealth::default()
        }),
        assessment: None,
        live: None,
        live_bytes: Some(azlin_proto::units::ByteSize::new(0)),
        updated_at: T0,
    }
}

fn serials() -> BTreeMap<String, String> {
    BTreeMap::from([("3333cccc4444dddd".to_string(), "ZL2ABC12".to_string())])
}

#[test]
fn a_disk_out_and_empty_says_which_bay_and_serial_to_pull() {
    let r = life_row(
        "node-a",
        &row(Lifecycle::SafeToRemove, Some(DiskState::Out)),
        &serials(),
        T0,
    );
    assert_eq!(r.serial, "ZL2ABC12");
    assert_eq!(
        r.safe_to_remove.as_deref(),
        Some("safe to remove: Slot 03, serial ZL2ABC12")
    );
    assert_eq!(r.smart.as_ref().and_then(|s| s.pending), Some(2));
    assert!(!r.stale);
    let doc = LifeDoc::from_rows(vec![r]);
    assert_eq!(
        doc.safe_to_remove,
        vec!["node-a: safe to remove: Slot 03, serial ZL2ABC12"]
    );
    assert!(life_text(&doc).contains("safe to remove: Slot 03, serial ZL2ABC12"));
}

#[test]
fn without_the_inventory_key_the_serial_stays_unknown_and_the_tag_names_the_disk() {
    let r = life_row(
        "node-a",
        &row(Lifecycle::SafeToRemove, Some(DiskState::Out)),
        &BTreeMap::new(),
        T0,
    );
    assert_eq!(r.serial, "");
    assert_eq!(
        r.safe_to_remove.as_deref(),
        Some("safe to remove: Slot 03, disk 3333cccc4444dddd (the serial needs the inventory key)")
    );
}

#[test]
fn a_running_burn_in_shows_its_phase_share_and_time_left() {
    let mut x = row(Lifecycle::BurnIn, Some(DiskState::BurnIn));
    let mut p = Progress::start(
        "br_1",
        "3333cccc4444dddd",
        "azlin-data2",
        16_000_000_000_000,
        T0 - 36_000,
    );
    p.phase = Phase::Write;
    p.phase_permille = 500;
    p.updated_at = T0;
    x.burnin = Some(p);
    let r = life_row("node-a", &x, &serials(), T0);
    let b = r.burnin.as_ref().unwrap();
    assert_eq!(b.phase, "write");
    assert_eq!(b.permille, 175);
    assert!(
        b.eta_secs.is_some_and(|s| s.get() > 36_000),
        "{:?}",
        b.eta_secs
    );
    assert!(life_text(&LifeDoc::from_rows(vec![r])).contains("burn-in 17.5 % (write)"));
}

#[test]
fn a_row_past_its_nodes_write_interval_is_stale() {
    let r = life_row(
        "node-a",
        &row(Lifecycle::Serving, Some(DiskState::In)),
        &serials(),
        T0 + STALE_SECS.to_i64() + 1,
    );
    assert!(r.stale);
    assert!(life_text(&LifeDoc::from_rows(vec![r])).contains("stale"));
}

/// TESTREVIEW27 (disklife_tests.rs:117, ARCH27 K1-8): nodes write a row at least every hour, at
/// one of their looks; a row as old as that is a healthy one, not stale.
#[test]
fn stale_secs_exceeds_the_nodes_write_interval() {
    use azinit::s3d::disklife::{LOOK_SECS, ROW_SECS};
    assert!(STALE_SECS.to_i64() > ROW_SECS.to_i64() + LOOK_SECS.get() as i64);
    let healthy = life_row(
        "node-a",
        &row(Lifecycle::Serving, Some(DiskState::In)),
        &serials(),
        T0 + ROW_SECS.to_i64() + LOOK_SECS.get() as i64,
    );
    assert!(!healthy.stale, "written an hour and a look ago: on time");
    let half = life_row(
        "node-a",
        &row(Lifecycle::Serving, Some(DiskState::In)),
        &serials(),
        T0 + 1801,
    );
    assert!(!half.stale, "half an hour: on time");
}

#[test]
fn each_disk_says_what_the_operator_does_next() {
    let ask = |life, state, level: Option<(Level, u32)>| {
        let mut x = row(life, state);
        x.assessment = level.map(|(level, weight_milli)| Assessment {
            level,
            reasons: vec!["SMART 197 (pending sectors) grew by 2 within a week".into()],
            weight_milli,
            hot: false,
        });
        advice("node-a", &x)
    };
    let a = ask(
        Lifecycle::Suspect,
        Some(DiskState::In),
        Some((Level::Suspect, 500)),
    );
    assert!(
        a.iter().any(|s| s.contains("azctl disk weight 12 500")),
        "{a:?}"
    );
    let a = ask(
        Lifecycle::DrainAdvised,
        Some(DiskState::In),
        Some((Level::Drain, 500)),
    );
    assert!(
        a.iter().any(|s| s.contains("azctl disk state 12 draining")),
        "{a:?}"
    );
    let a = ask(Lifecycle::Drained, Some(DiskState::Draining), None);
    assert!(
        a.iter().any(|s| s.contains("azctl disk state 12 out")),
        "{a:?}"
    );
    let a = ask(Lifecycle::Ready, Some(DiskState::BurnIn), None);
    assert!(a.iter().any(|s| s.contains("azctl map plan")), "{a:?}");
    let a = ask(Lifecycle::Untested, Some(DiskState::BurnIn), None);
    assert!(
        a.iter()
            .any(|s| s.contains("azctl disk burnin node-a azlin-data2")),
        "{a:?}"
    );
    let a = ask(Lifecycle::BurnInFailed, Some(DiskState::BurnIn), None);
    assert!(a.iter().any(|s| s.contains("azctl disk replace")), "{a:?}");
    assert!(ask(
        Lifecycle::Serving,
        Some(DiskState::In),
        Some((Level::Ok, 1000))
    )
    .is_empty());
}

#[test]
fn a_burn_in_request_names_the_disk_and_the_typed_serial_must_match() {
    let rows = vec![row(Lifecycle::Untested, Some(DiskState::BurnIn))];
    for name in ["azlin-data2", "3333cccc4444dddd", "sdc", "ZL2ABC12"] {
        assert!(pick_row(&rows, &serials(), name).is_some(), "{name}");
    }
    assert!(pick_row(&rows, &serials(), "azlin-data9").is_none());
    assert!(typed_ok("ZL2ABC12", "ZL2ABC12", "3333cccc4444dddd"));
    assert!(typed_ok(" ZL2ABC12 ", "ZL2ABC12", "3333cccc4444dddd"));
    assert!(typed_ok("3333cccc4444dddd", "ZL2ABC12", "3333cccc4444dddd"));
    assert!(!typed_ok("azlin-data2", "ZL2ABC12", "3333cccc4444dddd"));
    assert!(!typed_ok("", "", "3333cccc4444dddd"));
    assert!(
        !typed_ok("zl2abc12", "ZL2ABC12", "3333cccc4444dddd"),
        "exactly the serial"
    );
}

#[test]
fn a_row_counts_only_with_its_nodes_signature() {
    let seed = Seed([7; 32]);
    let pk = seed.public_keys().0;
    let signed = row(Lifecycle::Serving, Some(DiskState::In))
        .sign(&seed)
        .unwrap();
    let raw = |s: &azlin_proto::disklife::SignedRow| {
        BTreeMap::from([
            ("node_id".to_string(), s.node_id.to_string()),
            ("disk_tag".to_string(), s.tag.clone()),
            ("lifecycle".to_string(), s.lifecycle.clone()),
            ("updated_at".to_string(), s.updated_at.to_string()),
            ("body".to_string(), s.body.clone()),
            ("sig".to_string(), s.sig.clone()),
        ])
    };
    let keys = BTreeMap::from([(7i64, ("node-a".to_string(), pk.clone()))]);
    let got = verified_rows(&[raw(&signed)], &keys);
    assert_eq!(got.len(), 1);
    assert!(got[0].1.is_ok());
    let mut forged = signed.clone();
    forged.body = forged.body.replace("Slot 03", "Slot 09");
    let got = verified_rows(&[raw(&forged)], &keys);
    assert!(got[0].1.is_err(), "a changed body is not trusted");
    let unknown = verified_rows(&[raw(&signed)], &BTreeMap::new());
    assert!(unknown[0].1.is_err(), "a row of a node azctl does not know");
}
