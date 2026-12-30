//! The node's side of a disk's life: which disk a request names, the counters the samples are
//! made of, the events of every change, and the rows that reach Turso.

use std::path::PathBuf;

use azlin_proto::disklife::burnin::Phase;
use azlin_proto::disklife::health::{DiskHealth, Protocol};
use azlin_proto::disklife::monitor::{Level, Sample};
use azlin_proto::disklife::Lifecycle;
use azlin_proto::inventory::{BurnInRecord, BurnInResult, DiskRole, InvDisk, SmartSummary};
use azlin_proto::placement::{ClusterMap, Disk, DiskState, Rule};

use super::*;

fn disk(label: &str, serial: &str, tag: &str) -> DataDisk {
    DataDisk {
        label: label.into(),
        dir: PathBuf::from(format!("/data/{label}")),
        dev: "sdc".into(),
        serial: serial.into(),
        tag: tag.into(),
        inv: InvDisk {
            tag: tag.into(),
            dev: "sdc".into(),
            model: "WDC WUH721816ALE6L4".into(),
            firmware: String::new(),
            size_bytes: 16_000_000_000_000,
            rotational: true,
            zoned: "none".into(),
            transport: "sata".into(),
            raid_virtual: false,
            trim: Some(false),
            smart: None,
            role: DiskRole::Data,
        },
        slot: "Slot 03".into(),
    }
}

#[test]
fn a_request_names_a_disk_by_label_tag_serial_or_kernel_name() {
    let disks = vec![
        disk("azlin-data1", "ZL2AAA", "1111aaaa2222bbbb"),
        disk("azlin-data2", "ZL2BBB", "3333cccc4444dddd"),
    ];
    for name in ["azlin-data2", "3333cccc4444dddd", "ZL2BBB", " ZL2BBB "] {
        assert_eq!(
            pick(&disks, name).map(|d| d.label.as_str()),
            Some("azlin-data2"),
            "{name:?}"
        );
    }
    assert!(pick(&disks, "azlin-data9").is_none());
    assert!(pick(&disks, "").is_none());
}

#[test]
fn the_wipe_is_confirmed_only_by_naming_this_disk() {
    let d = disk("azlin-data2", "ZL2BBB", "3333cccc4444dddd");
    let req = |confirm: &str, wipe| BurnInRequest {
        disk: "azlin-data2".into(),
        confirm: confirm.into(),
        wipe,
        format: false,
    };
    assert!(confirmed(&req("ZL2BBB", true), &d));
    assert!(confirmed(&req("3333cccc4444dddd", true), &d));
    assert!(!confirmed(&req("ZL2BBB", false), &d), "no wipe asked");
    assert!(!confirmed(&req("ZL2AAA", true), &d), "another disk");
    assert!(!confirmed(&req("", true), &d));
    assert!(
        !confirmed(&req("azlin-data2", true), &d),
        "the label moves between disks"
    );
}

#[test]
fn the_block_statistics_give_the_mean_read_time_between_two_looks() {
    let a = BlockStat::parse("  1000   20  8000  5000   10   0   80   30    0   900  5030 0 0 0 0")
        .unwrap();
    assert_eq!(
        a,
        BlockStat {
            reads: 1000,
            read_ms: 5000
        }
    );
    let b = BlockStat {
        reads: 1100,
        read_ms: 6500,
    };
    assert_eq!(read_ms(a, b), Some(15));
    assert_eq!(read_ms(a, a), None, "no reads");
    assert_eq!(
        read_ms(b, a),
        None,
        "the counters went back (a re-plugged disk)"
    );
    assert_eq!(BlockStat::parse("garbage"), None);
    assert_eq!(BlockStat::parse(""), None);
}

#[test]
fn the_bay_is_the_enclosures_slot_name_else_the_scsi_address() {
    let names = vec![
        "driver".to_string(),
        "enclosure_device:Slot 03".to_string(),
        "power".to_string(),
    ];
    assert_eq!(slot_of(&names, Some("0:0:3:0")), "Slot 03");
    assert_eq!(
        slot_of(&["driver".to_string()], Some("0:0:3:0")),
        "SCSI 0:0:3:0"
    );
    assert_eq!(slot_of(&[], None), "");
}

fn map_with(state: DiskState) -> ClusterMap {
    let mut m = azlin_proto::placement::fixture::first("eu1", Rule::ONE_SERVER, 1000);
    m.disks.push(Disk {
        id: 12,
        server: 7,
        tag: "3333cccc4444dddd".into(),
        capacity_gb: 16_000,
        state,
        weight_milli: 1000,
    });
    m.disks.push(Disk {
        id: 13,
        server: 8,
        tag: "5555eeee6666ffff".into(),
        capacity_gb: 16_000,
        state: DiskState::In,
        weight_milli: 1000,
    });
    m
}

#[test]
fn a_disk_is_found_in_the_map_by_its_tag_on_this_server_only() {
    let m = map_with(DiskState::Draining);
    assert_eq!(
        map_disk(Some(&m), 7, "3333cccc4444dddd"),
        Some((12, DiskState::Draining))
    );
    assert_eq!(
        map_disk(Some(&m), 7, "5555eeee6666ffff"),
        None,
        "another server's"
    );
    assert_eq!(map_disk(None, 7, "3333cccc4444dddd"), None);
}

fn health(pending: u64, failed: bool) -> DiskHealth {
    DiskHealth {
        label: "azlin-data2".into(),
        dev: "sdc".into(),
        at: 5000,
        protocol: Protocol::Ata,
        smart: SmartSummary {
            readable: true,
            passed: Some(!failed),
            reallocated: Some(1),
            pending: Some(pending),
            offline_uncorrectable: Some(0),
            temp_c: Some(40),
            power_on_hours: Some(30_000),
            ..SmartSummary::default()
        },
        ..DiskHealth::default()
    }
}

#[test]
fn a_sample_takes_the_counters_and_keeps_the_running_totals_across_reboots() {
    let first = sample(
        1000,
        Some(&health(0, false)),
        None,
        Some(5),
        0,
        Some(12),
        Some(11),
    );
    assert_eq!(first.pending, Some(0));
    assert_eq!(first.reallocated, Some(1));
    assert_eq!(first.io_errors, 5);
    assert_eq!(first.io_errors_raw, 5);
    assert_eq!(first.read_ms, Some(12));
    assert_eq!(first.temp_c, Some(40));
    assert!(!first.smart_failed);
    // the node rebooted: the kernel's count starts over at 2
    let next = sample(
        1600,
        Some(&health(3, true)),
        Some(&first),
        Some(2),
        1,
        None,
        None,
    );
    assert_eq!(next.io_errors, 7);
    assert_eq!(next.io_errors_raw, 2);
    assert_eq!(next.scrub_bad, 1);
    assert!(next.smart_failed);
    // no reading: the counters stay unknown, the totals stay
    let blind = sample(2200, None, Some(&next), None, 1, None, None);
    assert_eq!(blind.pending, None);
    assert_eq!(blind.io_errors, 7);
}

/// TESTREVIEW27 monitor_tests.rs:40: init's health file stopped being renewed (its SMART reads
/// fail); a reading a day old or more no longer counts as now, so the counters go silent and the
/// monitor's silent-counter rule finds it - before, the old counters were sampled as current for
/// ever and the disk stayed Ok.
#[test]
fn a_health_reading_a_day_old_is_no_reading() {
    let h = health(4, false);
    let fresh = sample(h.at + 23 * 3600, Some(&h), None, None, 0, None, None);
    assert_eq!(fresh.pending, Some(4));
    let stale = sample(h.at + 24 * 3600, Some(&h), None, None, 0, None, None);
    assert_eq!(stale.pending, None, "a day-old reading was sampled as now");
    assert_eq!(stale.reallocated, None);
}

fn seen(lifecycle: Lifecycle, level: Level) -> Seen {
    Seen {
        lifecycle,
        level,
        hot: false,
    }
}

#[test]
fn every_change_of_a_disk_is_an_event_and_what_needs_the_operator_is_a_warning() {
    let reasons = vec!["SMART 197 (pending sectors) grew by 2 within a week".to_string()];
    let ev = |old: Option<Seen>, new: Seen| {
        transitions(
            "azlin-data2",
            "3333cccc4444dddd",
            "Slot 03",
            old.as_ref(),
            &new,
            &reasons,
        )
    };
    assert!(ev(
        Some(seen(Lifecycle::Serving, Level::Ok)),
        seen(Lifecycle::Serving, Level::Ok)
    )
    .is_empty());
    let up = ev(
        Some(seen(Lifecycle::Serving, Level::Ok)),
        seen(Lifecycle::Suspect, Level::Suspect),
    );
    assert!(
        up.iter()
            .any(|(l, m)| *l == log::Level::Warn && m.contains("197")),
        "{up:?}"
    );
    let drain = ev(
        Some(seen(Lifecycle::Suspect, Level::Suspect)),
        seen(Lifecycle::DrainAdvised, Level::Drain),
    );
    assert!(
        drain.iter().any(|(l, _)| *l == log::Level::Error),
        "{drain:?}"
    );
    let pull = ev(
        Some(seen(Lifecycle::Draining, Level::Ok)),
        seen(Lifecycle::SafeToRemove, Level::Ok),
    );
    assert!(
        pull.iter().any(|(l, m)| *l == log::Level::Warn
            && m.contains("safe to remove")
            && m.contains("Slot 03")),
        "{pull:?}"
    );
    let ready = ev(
        Some(seen(Lifecycle::BurnIn, Level::Ok)),
        seen(Lifecycle::Ready, Level::Ok),
    );
    assert!(
        ready.iter().all(|(l, _)| *l == log::Level::Info),
        "{ready:?}"
    );
    assert!(!ready.is_empty());
    let back = ev(
        Some(seen(Lifecycle::Suspect, Level::Suspect)),
        seen(Lifecycle::Serving, Level::Ok),
    );
    assert!(back.iter().all(|(l, _)| *l == log::Level::Info) && !back.is_empty());
    let mut hot = seen(Lifecycle::Serving, Level::Ok);
    hot.hot = true;
    let heat = ev(Some(seen(Lifecycle::Serving, Level::Ok)), hot);
    assert!(
        heat.iter()
            .any(|(l, m)| *l == log::Level::Warn && m.contains("55")),
        "{heat:?}"
    );
    let first = ev(None, seen(Lifecycle::Untested, Level::Ok));
    assert!(first.iter().all(|(l, _)| *l == log::Level::Info));
    // the map lets in a disk this node never burned in: it takes no shards, the operator must know
    let gap = ev(
        Some(seen(Lifecycle::Ready, Level::Ok)),
        seen(Lifecycle::Untested, Level::Ok),
    );
    assert!(gap.iter().all(|(l, _)| *l == log::Level::Info));
}

/// A disk the map has in that stops taking shards because its burn-in marker went missing (or
/// is another node's) needs the operator: an error, not a quiet "untested".
#[test]
fn a_serving_disk_that_loses_its_burn_in_marker_is_an_error() {
    let lost = transitions(
        "azlin-data4",
        "5555eeee6666ffff",
        "",
        Some(&seen(Lifecycle::Serving, Level::Ok)),
        &seen(Lifecycle::Untested, Level::Ok),
        &[],
    );
    assert!(
        lost.iter()
            .any(|(l, m)| *l == log::Level::Error && m.contains("burn-in")),
        "{lost:?}"
    );
    let new_disk = transitions(
        "azlin-data4",
        "5555eeee6666ffff",
        "",
        None,
        &seen(Lifecycle::Untested, Level::Ok),
        &[],
    );
    assert!(
        new_disk.iter().all(|(l, _)| *l == log::Level::Info),
        "a new disk is just untested: {new_disk:?}"
    );
}

#[test]
fn the_rows_for_turso_are_the_tables_columns() {
    let seed = azlin_proto::keys::Seed([7; 32]);
    let row = azlin_proto::disklife::DiskRow {
        node_id: 7,
        tag: "3333cccc4444dddd".into(),
        label: "azlin-data2".into(),
        dev: "sdc".into(),
        slot: "Slot 03".into(),
        map_disk: Some(12),
        map_state: Some(DiskState::In),
        lifecycle: Lifecycle::Serving,
        burnin: None,
        health: None,
        assessment: None,
        live: Some(10),
        live_bytes: Some(azlin_proto::units::ByteSize::gib(1)),
        updated_at: 5000,
    }
    .sign(&seed)
    .unwrap();
    let st = disk_state_stmt(&row);
    assert!(st.sql.starts_with("insert into disk_states"), "{}", st.sql);
    assert!(st.sql.contains("on conflict(node_id, disk_tag) do update"));
    let rec = super::super::burnin::RunRecord {
        record: BurnInRecord {
            serial: "ZL2BBB".into(),
            tag: "3333cccc4444dddd".into(),
            model: "WDC WUH721816ALE6L4".into(),
            capacity_bytes: 16_000_000_000_000,
            node_id: 7,
            run_id: "br_one".into(),
            started_at: 1000,
            finished_at: 300_000,
            result: BurnInResult::Passed,
            smart_before: SmartSummary::default(),
            smart_after: SmartSummary::default(),
            reason: String::new(),
        },
        sig: "c2ln".into(),
    };
    let st = burnin_record_stmt(&rec, "sealed");
    assert!(
        st.sql.starts_with("insert into burnin_records"),
        "{}",
        st.sql
    );
    assert!(st.sql.contains("on conflict(run_id) do nothing"));
    assert!(
        !format!("{:?}", st.args).contains("ZL2BBB"),
        "the serial goes sealed only"
    );
}

#[test]
fn a_progress_reports_its_phase_and_share_for_the_page() {
    let mut p = azlin_proto::disklife::burnin::Progress::start("br_1", "t", "azlin-data2", 1, 0);
    p.phase = Phase::Read;
    p.phase_permille = 500;
    let v = progress_view(&p);
    assert_eq!(v.phase, Phase::Read);
    assert_eq!(v.permille, p.total_permille());
    // the wire names the phase as the page shows it
    assert_eq!(serde_json::to_value(&v).unwrap()["phase"], "read");
    let _ = Sample::default();
}

/// A disk's I/O errors are the reads the store asked of it that failed. The kernel's per-device
/// `ioerr_cnt` is no such count: it counts every SCSI command that ended with an error status,
/// the health reader's own LOG SENSE or ATA pass-through a disk refuses and the unit attentions
/// after a reset among them. On the stage 0 VM it grew by 35 on every disk in half an hour of
/// health reads, and the monitor advised all of them to drain. Process mode, which has no
/// device, counts the same way.
#[test]
fn a_disk_s_io_errors_are_the_store_s_failed_reads_not_the_kernel_s_command_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = disk("azlin-data3", "ZL0003", "t3");
    d.dir = dir.path().to_path_buf();
    d.dev = "azlin-no-such-device".into();
    for process in [true, false] {
        let reads = ReadStats {
            io_errors: 7,
            ..Default::default()
        };
        let raw = read_raw(1, "pk", &d, process, Some(reads));
        assert_eq!(raw.io_raw, Some(7), "process mode: {process}");
    }
}

fn blank(dev: &str, serial: &str, model: &str) -> (InvDisk, Option<String>) {
    let mut d = disk("x", serial, "t").inv;
    d.dev = dev.into();
    d.model = model.into();
    d.tag = format!("tag-{serial}");
    d.role = DiskRole::Blank;
    d.smart = None;
    (d, Some(serial.into()))
}

/// A burn-in with `format` takes a blank disk the operator named and confirmed by its serial or
/// tag: it is to be formatted with the lowest free data label. A disk that is not blank, a wrong
/// confirmation and a model admission refuses are refused before anything is written; a local
/// VM's virtual disks are taken as they are.
#[test]
fn a_blank_disk_is_formatted_only_when_confirmed_and_its_model_admitted() {
    let disks = vec![
        blank("sdm", "ZL0001", "WDC WUH721816ALE6L4"),
        blank("sdn", "ZL0002", "ST8000DM004"),
    ];
    let used: Vec<String> = (0..12).map(|i| format!("azlin-data{i}")).collect();
    let req = |disk: &str, confirm: &str| BurnInRequest {
        disk: disk.into(),
        confirm: confirm.into(),
        wipe: true,
        format: true,
    };
    assert_eq!(
        format_plan(&disks, &req("sdm", "ZL0001"), &used, false),
        Ok(("sdm".into(), "azlin-data12".into(), "tag-ZL0001".into()))
    );
    assert_eq!(
        format_plan(&disks, &req("tag-ZL0001", "tag-ZL0001"), &used, false).map(|p| p.0),
        Ok("sdm".into())
    );
    let wrong = format_plan(&disks, &req("sdm", "ZL0002"), &used, false);
    assert!(matches!(wrong, Err((409, _))), "{wrong:?}");
    let smr = format_plan(&disks, &req("sdn", "ZL0002"), &used, false);
    assert!(matches!(smr, Err((409, _))), "{smr:?}");
    assert!(
        format_plan(&disks, &req("sdn", "ZL0002"), &used, true).is_ok(),
        "a VM's disk"
    );
    let none = format_plan(&disks, &req("sdx", "ZL0001"), &used, false);
    assert!(matches!(none, Err((404, _))), "{none:?}");
}

/// A disk that reports no serial (a VM's disk without one, some USB bridges) is still a blank disk
/// the operator may format: it is named and confirmed by its tag, as `azctl disk burnin` asks.
#[test]
fn a_blank_disk_without_a_serial_is_confirmed_by_its_tag() {
    let (mut d, _) = blank("sdo", "", "QEMU HARDDISK");
    d.tag = "tag-sdo".into();
    let disks = vec![(d, None)];
    let req = |disk: &str, confirm: &str| BurnInRequest {
        disk: disk.into(),
        confirm: confirm.into(),
        wipe: true,
        format: true,
    };
    assert_eq!(
        format_plan(&disks, &req("sdo", "tag-sdo"), &[], true),
        Ok(("sdo".into(), "azlin-data0".into(), "tag-sdo".into()))
    );
    let unconfirmed = format_plan(&disks, &req("sdo", ""), &[], true);
    assert!(matches!(unconfirmed, Err((409, _))), "{unconfirmed:?}");
}

/// Process mode has no `/sys/block`: the store's count of a directory disk's reads and the
/// milliseconds they took make its samples, so the latency rule judges a slow directory disk as
/// it does a slow disk on a server.
#[test]
fn process_mode_s_read_times_are_the_store_s() {
    let prev = ReadStats {
        preads: 10,
        read_ms: Millis::new(100),
        ..Default::default()
    };
    let now = ReadStats {
        preads: 14,
        read_ms: Millis::new(1700),
        ..Default::default()
    };
    assert_eq!(read_ms(store_stat(&prev), store_stat(&now)), Some(400));
}

/// The disk monitor takes a disk out after a few reads timed out within an hour; the hour is
/// counted from the store's running count as each look saw it, and the read timeouts reached
/// the rules as 0 whatever the store counted.
#[test]
fn the_read_timeouts_of_the_last_hour_come_from_the_store_s_count() {
    let seen = [(0, 0), (1_000, 2), (3_000, 5), (4_000, 6)];
    assert_eq!(timeouts_within_hour(&seen, 4_000), 6, "all within the hour");
    assert_eq!(
        timeouts_within_hour(&seen, 5_000),
        4,
        "the two before 1400 are older"
    );
    assert_eq!(
        timeouts_within_hour(&seen, 10_000),
        0,
        "none in the last hour"
    );
    let late = [(3_000, 4), (3_500, 5)];
    assert_eq!(
        timeouts_within_hour(&late, 3_500),
        1,
        "the first look is the baseline"
    );
    assert_eq!(timeouts_within_hour(&[], 100), 0);
    let reopened = [(0, 3), (600, 4), (1_200, 1), (1_800, 2)];
    assert_eq!(
        timeouts_within_hour(&reopened, 1_800),
        3,
        "a new reader's count adds on: 3 -> 4, then 1 and 2 of the new one"
    );
}

/// R01 / e33cbd7a / 178f26fb: a disk that holds the metadata group (`meta/` with raft.db and
/// meta.db, or the log's mirror) is never offered for pulling, and its burn-in's wipe takes the
/// shard directory alone: meta.db and raft.db stay byte for byte. No test covered it.
#[test]
fn a_disk_holding_the_metadata_group_is_burned_in_but_never_offered_for_pulling() {
    let root = tempfile::tempdir().unwrap();
    let data0 = root.path().join("azlin-data0");
    let data1 = root.path().join("azlin-data1");
    let data2 = root.path().join("azlin-data2");
    let meta = data0.join("meta");
    std::fs::create_dir_all(&meta).unwrap();
    std::fs::write(meta.join("raft.db"), b"the log").unwrap();
    std::fs::write(meta.join("meta.db"), b"the metadata").unwrap();
    std::fs::create_dir_all(data1.join("meta-mirror")).unwrap();
    std::fs::write(data1.join("meta-mirror").join("raft.db"), b"the mirror").unwrap();
    std::fs::create_dir_all(&data2).unwrap();
    let paths = crate::s3d::placed::MetaPaths {
        dir: meta.clone(),
        mirror: Some(data1.join("meta-mirror")),
        indexes: None,
    };
    // never empty, so never offered for pulling: the group's disk and the mirror's
    assert!(holds_meta_at(&paths, &data0));
    assert!(holds_meta_at(&paths, &data1));
    assert!(!holds_meta_at(&paths, &data2), "a plain data disk");
    // X-DELTA-INTEGRITY3-12: a `meta/` that cannot be looked at is not "none" - the disk may hold the only
    // copy, and a disk that cannot be counted is never empty. `is_dir()` read the failure as absent and the
    // plain disk was offered for pulling.
    for sub in ["meta", "meta-mirror"] {
        let planted = crate::util::present::fault::plant(&data2.join(sub));
        assert!(
            holds_meta_at(&paths, &data2),
            "a {sub}/ that cannot be looked at counted as none"
        );
        assert!(planted.fired() >= 1);
    }
    // a meta/ another configuration left counts too: it may be the only copy
    let elsewhere = crate::s3d::placed::MetaPaths {
        dir: root.path().join("ssd").join("meta"),
        mirror: None,
        indexes: None,
    };
    assert!(holds_meta_at(&elsewhere, &data0));
    // the wipe before its burn-in takes the shard directory and nothing else
    let shards = crate::s3d::store::shard::volume::shard_dir(&data0);
    std::fs::create_dir_all(&shards).unwrap();
    std::fs::write(shards.join("v00000001.dat"), b"old shards").unwrap();
    remove_shard_dir(&data0).unwrap();
    assert!(!shards.exists(), "the shard directory stayed");
    assert_eq!(std::fs::read(meta.join("raft.db")).unwrap(), b"the log");
    assert_eq!(
        std::fs::read(meta.join("meta.db")).unwrap(),
        b"the metadata"
    );
    // a disk without a shard directory wipes to nothing
    remove_shard_dir(&data2).unwrap();
}

/// TESTROUND29: no-burn-in-record-never-in's map had the unburned disk In for 6 s between two
/// 60 s beats, so no look saw it and the node never paged; disk-returns' disk, taken back, kept
/// the drain advice of its failed writes until the next beat and took no shard. A new map, and a
/// disk that fails or comes back, end the beat.
#[test]
fn testround29_a_new_map_or_a_disk_back_ends_the_beat() {
    let p = |epoch: Option<u64>, serving: &[u32]| Placing {
        epoch,
        serving: serving.to_vec(),
    };
    let looked = p(Some(1), &[1, 2, 3]);
    assert!(!p(Some(1), &[1, 2, 3]).changed_since(&looked));
    assert!(p(Some(2), &[1, 2, 3]).changed_since(&looked), "a new map");
    assert!(p(Some(1), &[1, 3]).changed_since(&looked), "a disk failed");
    assert!(
        p(Some(1), &[1, 2, 3, 4]).changed_since(&looked),
        "a disk back"
    );
    assert!(
        !p(None, &[1, 2, 3]).changed_since(&looked),
        "no map is no new one"
    );
    assert!(
        p(Some(1), &[]).changed_since(&p(None, &[])),
        "the first map"
    );
}

/// Test review 3/4: a disk look that could not list the disks still counted as the first look, and
/// the first drain advice then went out empty (K4-8). Driven through the monitor's own step.
#[test]
fn a_failed_first_disk_look_does_not_release_the_drain_advice() {
    let start = crate::s3d::startup::Startup::default();
    note_look(&start, false);
    assert!(
        !start.disks_looked(),
        "a failed look released the drain advice"
    );
    note_look(&start, true);
    assert!(start.disks_looked());
}

/// DURABLE27 round 2 (a K4 pattern): the read timeouts' hour lived in memory. A node restarted more
/// often than hourly started it over each time, and the store's count starts over too, so a disk
/// whose reads time out never reached the hour's limit. The looks are kept in the disk's history
/// file, and the count's restart is taken as a new count.
#[test]
fn round2_the_read_timeouts_hour_survives_a_restart() {
    let d = tempfile::tempdir().unwrap();
    let t = 1_800_000_000i64;
    let before = HistoryFile {
        v: 1,
        history: Vec::new(),
        scrub_bad: 0,
        timeouts: vec![(t - 3000, 0), (t - 1800, 5)],
    };
    save_history(d.path(), &before);
    let file = load_history(d.path());
    assert_eq!(
        file.timeouts, before.timeouts,
        "the hour's looks were not kept"
    );
    // after the restart the store counts from 0 again
    let mut seen = file.timeouts;
    seen.push((t - 60, 0));
    seen.push((t, 2));
    assert_eq!(
        timeouts_within_hour(&seen, t),
        7,
        "the timeouts before the restart left the hour"
    );
    // without the kept looks only the 2 since the restart counted
    assert_eq!(timeouts_within_hour(&[(t - 60, 0), (t, 2)], t), 2);
    // a file from before the field reads as no looks
    std::fs::write(
        d.path().join(HISTORY_FILE),
        br#"{"v":1,"history":[],"scrub_bad":0}"#,
    )
    .unwrap();
    assert!(load_history(d.path()).timeouts.is_empty());
}

/// DURABLE27 round 2 (test review: R01 / e33cbd7a / 178f26fb were tested only through the
/// helpers): driven through the disk monitor's own counting and the burn-in's own wipe, with a
/// shard store and a v1 store on the disks. A disk holding the metadata group counts one byte
/// more than it stores (never offered for pulling, still burned in), a plain one what it stores,
/// shard volumes without a map count; the wipe closes the disk's shards and takes their directory,
/// pauses the v1 store there, and leaves meta.db and raft.db byte for byte.
#[tokio::test]
async fn round2_the_count_and_the_wipe_of_a_disk_holding_the_metadata_group() {
    use crate::s3d::store::faults::Faults;
    use crate::s3d::store::shard::index::IndexConfig;
    use crate::s3d::store::shard::reader::ReadConfig;
    use crate::s3d::store::shard::{BurnInGate, DiskSpec, ShardConfig, ShardStore};
    let root = tempfile::tempdir().unwrap();
    let data0 = root.path().join("azlin-data0");
    let data2 = root.path().join("azlin-data2");
    let meta = data0.join("meta");
    std::fs::create_dir_all(&meta).unwrap();
    std::fs::write(meta.join("raft.db"), b"the log").unwrap();
    std::fs::write(meta.join("meta.db"), b"the metadata").unwrap();
    let specs = [0u32, 2]
        .iter()
        .map(|&id| DiskSpec {
            id,
            dir: root.path().join(format!("azlin-data{id}")),
            index: None,
            tag: format!("t{id}"),
        })
        .collect();
    let cfg = ShardConfig {
        volume_bytes: 256 * 1024,
        preallocate: false,
        queue_bytes: 16 << 20,
        queue_wait: Duration::from_secs(2),
        read: ReadConfig {
            threads: 2,
            queue: 64,
            direct: false,
            ..ReadConfig::default()
        },
        index: IndexConfig { cache_kib: 1024 },
        burnin: BurnInGate::Off,
    };
    let key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
    let shards = ShardStore::open(specs, key, Arc::new(Faults::default()), cfg).unwrap();
    let v1 = crate::s3d::store::Store::open(
        &[data0.clone(), data2.clone()],
        1 << 20,
        crate::s3d::store::Admission::for_node(1, true),
    )
    .unwrap();
    let life = DiskLife::default();
    let paths = crate::s3d::placed::MetaPaths {
        dir: meta.clone(),
        mirror: None,
        indexes: None,
    };
    let side = DiskSide {
        shards: Some(&shards),
        meta_paths: &paths,
        has_map: true,
        store: &v1,
        life: &life,
    };
    let d0 = DataDisk {
        dir: data0.clone(),
        ..disk("azlin-data0", "S0", "t0")
    };
    let d2 = DataDisk {
        dir: data2.clone(),
        ..disk("azlin-data2", "S2", "t2")
    };
    let in0 = Some((0, DiskState::In));
    let in2 = Some((2, DiskState::In));
    let (stored0, live0) = (
        stored_bytes(&side, &d0, in0).await,
        live_bytes(&side, &d0, in0).await,
    );
    assert_eq!(live0, stored0 + 1, "the metadata group's disk looked empty");
    assert_eq!(
        live_bytes(&side, &d2, in2).await,
        stored_bytes(&side, &d2, in2).await,
        "a plain disk counts what it stores"
    );
    // without a map the shard volumes there count: whether they hold data is not known
    let no_map = DiskSide {
        has_map: false,
        ..side
    };
    let volumes = crate::s3d::store::shard::volume::shard_dir(&data2);
    std::fs::create_dir_all(&volumes).unwrap();
    std::fs::write(volumes.join("v000000ff.dat"), b"old shards").unwrap();
    assert!(stored_bytes(&no_map, &d2, None).await >= 1);
    // the wipe before the burn-in
    assert!(shards.has_disk(0));
    wipe(&no_map, &d0, in0).unwrap();
    assert!(
        !shards.has_disk(0),
        "the shard store still has the disk open"
    );
    assert!(!crate::s3d::store::shard::volume::shard_dir(&data0).exists());
    assert_eq!(std::fs::read(meta.join("raft.db")).unwrap(), b"the log");
    assert_eq!(
        std::fs::read(meta.join("meta.db")).unwrap(),
        b"the metadata"
    );
    let disk0 = v1.disk("azlin-data0").unwrap();
    assert!(!disk0.writable(), "the v1 store still writes to the disk");
    assert!(life.watch.lock().unwrap()["azlin-data0"].v1_paused);
    // what the disk counts after the wipe: the metadata group, and nothing of the shard store
    assert_eq!(
        live_bytes(&no_map, &d0, None).await,
        stored_bytes(&no_map, &d0, None).await + 1
    );
}

/// REVIEW28 B3-4: `stored_bytes` ended in `_ => 0` for a disk the map serves or drains and the store
/// has not got open (the node is starting, the index is rebuilding, the disk was detached), so a
/// draining disk read as empty: `Drained`, and AzCtl advised `azctl disk state N out` for a disk
/// that still held shards. Some bytes, never none; an `Out` disk stays 0 (its shards are rebuilt
/// elsewhere, and "safe to remove" needs it), and so does one the map does not list.
#[tokio::test]
async fn b3_4_a_draining_disk_the_store_has_not_open_is_not_counted_empty() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("azlin-data7");
    std::fs::create_dir_all(dir.join("volumes")).unwrap();
    std::fs::create_dir_all(dir.join("cold")).unwrap();
    let v1 = crate::s3d::store::Store::open(
        std::slice::from_ref(&dir),
        1 << 20,
        crate::s3d::store::Admission::for_node(1, true),
    )
    .unwrap();
    let life = DiskLife::default();
    let paths = crate::s3d::placed::MetaPaths {
        dir: root.path().join("meta"),
        mirror: None,
        indexes: None,
    };
    // no shard store: the disk is not open in it
    let side = DiskSide {
        shards: None,
        meta_paths: &paths,
        has_map: true,
        store: &v1,
        life: &life,
    };
    let d = DataDisk {
        dir: dir.clone(),
        ..disk("azlin-data7", "S7", "t7")
    };
    for state in [DiskState::Draining, DiskState::In] {
        let stored = stored_bytes(&side, &d, Some((7, state))).await;
        assert!(
            stored > 0,
            "{state:?}: a disk the store has not open read as empty"
        );
    }
    assert_eq!(stored_bytes(&side, &d, Some((7, DiskState::Out))).await, 0);
    assert_eq!(
        stored_bytes(&side, &d, None).await,
        0,
        "the map does not list it"
    );
    // what the node says of such a draining disk: draining, not drained
    let stored = stored_bytes(&side, &d, Some((7, DiskState::Draining))).await;
    let facts = azlin_proto::disklife::LifeFacts {
        map_state: Some(DiskState::Draining),
        live: Some(stored),
        ..Default::default()
    };
    assert_eq!(
        azlin_proto::disklife::lifecycle(&facts),
        Lifecycle::Draining
    );
}

/// K5-9: a health reading that exists but does not read refuses the burn-in's start. Before the
/// fix `read(..).ok().flatten()` made it "no reading", and the admission skipped its SMR, TRIM,
/// self-test and predicted-failure refusals.
#[test]
fn k5_9_a_broken_health_reading_refuses_the_burn_in_instead_of_skipping_its_checks() {
    use crate::s3d::health::HealthFiles;
    let health = tempfile::tempdir().unwrap();
    let req = tempfile::tempdir().unwrap();
    let files = HealthFiles::at(health.path(), req.path());
    let data = std::path::Path::new("/data/azlin-data3");
    assert_eq!(
        admission_reading("azlin-data3", files.read(data)),
        Ok(None),
        "setup: no reading yet is no reading"
    );
    std::fs::write(health.path().join("azlin-data3.json"), b"{broken").unwrap();
    let read = files.read(data);
    assert!(
        read.is_failed(),
        "setup: the broken file fails (the fault fired)"
    );
    let r = admission_reading("azlin-data3", read);
    assert!(
        matches!(&r, Err((503, why)) if why.contains("does not read")),
        "K5-9: a broken reading was taken as none: {r:?}"
    );
}

/// CHAOSSTORE28 smr-disk-refused: a new disk that admission refuses (drive-managed SMR) was
/// refused by `server confirm`, and the node holding it said nothing, so no disk-attention page
/// came. The node says each refusal once, as a warning; a disk the map holds is the map's
/// business (its own events), and an admitted one says nothing.
#[test]
fn chaosstore28_an_unmapped_disk_admission_refuses_is_said_once() {
    use azlin_proto::inventory::Verdict;
    let smr = || Verdict::Refuse {
        why:
            "sdc (ST8000DM004) spins and reports TRIM in IDENTIFY: almost always drive-managed SMR"
                .into(),
    };
    let mut said = None;
    let first = admission_event("azlin-data12", "t12", false, smr(), &mut said);
    let (level, msg) = first.expect("the refusal is said");
    assert_eq!(level, log::Level::Warn);
    assert!(msg.contains("azlin-data12") && msg.contains("SMR"), "{msg}");
    assert_eq!(
        admission_event("azlin-data12", "t12", false, smr(), &mut said),
        None,
        "said twice"
    );
    assert_eq!(
        admission_event("azlin-data12", "t12", true, smr(), &mut said),
        None
    );
    assert_eq!(
        said, None,
        "in the map, the refusal is no longer the node's to say"
    );
    let admitted = Verdict::Admit { weight_milli: 1000 };
    assert_eq!(
        admission_event("azlin-data3", "t3", false, admitted, &mut None),
        None
    );
}

/// X-DELTA-INTEGRITY3-12: after a burn-in the v1 store takes a disk back when no evacuation of the operator's
/// holds it - its EVACUATING marker is gone - and a marker that cannot be looked at is not a marker that is
/// gone: the disk stays out and the next look asks again. `exists()` read the failed stat as "gone" and
/// returned a disk an evacuation was emptying to the v1 store. Through `v1_back_after_burnin`, the decision
/// `look` makes at the end of a burn-in. RED by `exists()`: the disk's flag falls while the marker cannot be
/// looked at.
#[test]
fn x_delta_integrity3_12_a_marker_that_cannot_be_looked_at_keeps_the_v1_disk_out() {
    use crate::s3d::store::faults::Faults;
    use crate::s3d::store::{Disk as V1Disk, EVACUATING_MARKER};
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join(EVACUATING_MARKER);
    // the operator's evacuation runs: the disk opens evacuating
    std::fs::write(&marker, br#"{"since":5}"#).unwrap();
    let v1 = V1Disk::open(dir.path(), 1 << 20, Arc::new(Faults::default())).unwrap();
    let out = || v1.evacuating.load(Ordering::Relaxed);
    assert!(out(), "setup: the marker evacuates the disk");
    // the marker stays: settled, and the disk stays out
    v1_back_after_burnin(&v1, dir.path()).unwrap();
    assert!(out(), "a disk whose evacuation runs went back");
    // the marker is gone but its stat fails: the error, and the disk stays out
    std::fs::remove_file(&marker).unwrap();
    let planted = crate::util::present::fault::plant(&marker);
    assert!(
        v1_back_after_burnin(&v1, dir.path()).is_err(),
        "a marker that cannot be looked at was settled"
    );
    assert!(out(), "a marker that cannot be looked at was read as gone");
    assert_eq!(planted.fired(), 1);
    drop(planted);
    // gone, and looked at: the disk is back
    v1_back_after_burnin(&v1, dir.path()).unwrap();
    assert!(
        !out(),
        "the disk did not come back when its marker was gone"
    );
}

/// The `disk-attention` page the watcher opens at `now` for a node whose newest `disk_attention` event is
/// `at` (the rules of `azlin_proto::alerts`, over a healthy one-node block).
fn disk_attention_page_open(at: Option<i64>, now: i64) -> bool {
    use azlin_proto::alerts::{evaluate, BlockFacts, Class, Facts, NodeFacts};
    let facts = Facts {
        now,
        down_secs: Secs::new(120),
        blocks: vec![BlockFacts {
            id: 1,
            k: 1,
            m: 0,
            ..Default::default()
        }],
        nodes: vec![NodeFacts {
            id: 1,
            block_id: 1,
            created_at: UnixSecs::new(now - 30 * 86_400),
            reported_at: Some(now - 10),
            ready: true,
            disk_attention_at: at,
            ..Default::default()
        }],
        ..Default::default()
    };
    evaluate(&facts)
        .iter()
        .any(|a| a.class == Class::DiskAttention)
}

/// TR27-T5 through the call the production loop makes per disk (`DiskLife::judge`, then what `look` does with
/// its findings: the change of level is told by `transitions`, and `Watch::unread_due` tells again). A disk
/// whose SMART reads fail - init's health file is never renewed after day 0 - is a finding from a day on and
/// the node keeps telling it, so the `disk-attention` page (an event class: it closes a day after the last
/// event) is OPEN on day 8 and day 9, and it is not by the age of the first report: before, the node said it
/// once and the page closed on day 2 while the disk stayed unread for good. A reading that returns ends it.
#[test]
fn tr27_t5_a_node_whose_smart_read_fails_for_eight_days_keeps_the_disk_attention_page_open_on_day_eight(
) {
    let life = DiskLife::default();
    let h = health(0, false);
    let day = 86_400;
    let look_at = |t: i64, health: Option<&DiskHealth>| {
        life.judge(
            "azlin-data2",
            HistoryFile::default(),
            Look {
                t: UnixSecs::new(t),
                health,
                io_raw: None,
                timeouts_raw: None,
                stat: None,
                vanished: false,
                write_failed: false,
                own: Some(12),
                siblings: Some(11),
            },
        )
    };
    let told: std::cell::RefCell<Vec<i64>> = std::cell::RefCell::new(Vec::new());
    let node = disk("azlin-data2", "ZL0002", "t2");
    // `look`'s own step per disk: the findings, then `say` (the verdict, the change of the level and the repeat of
    // "no SMART reading"), over the record the node keeps of the disk; every Warn or Error event of it is a
    // `disk_attention` event the watcher pages (X-DELTA-NODE6-7: this test kept a copy of those lines of its own)
    let look = |t: i64, health: Option<&DiskHealth>| {
        let judged = look_at(t, health);
        let unread = judged.found.iter().any(|f| f.symptom == Symptom::NoReading);
        let mut events: Vec<(log::Level, String)> = Vec::new();
        {
            let mut w = life.watch.lock().unwrap_or_else(|p| p.into_inner());
            let e = w.entry("azlin-data2".to_string()).or_default();
            let said = say(
                e,
                &node,
                Told {
                    map: Some((2, DiskState::In)),
                    running: false,
                    burnin_failed: false,
                    marker_ok: true,
                    live: 100,
                    found: judged.found,
                    newest: judged.newest.as_ref(),
                },
                t,
                &mut events,
            );
            e.seen = Some(said.seen);
        }
        if events.iter().any(|(l, _)| *l <= log::Level::Warn) {
            told.borrow_mut().push(t);
        }
        unread
    };
    // day 0: init's reading is fresh; then it is never renewed (the same health file, ever older)
    let day8 = h.at + 8 * day;
    let mut step = 0;
    let mut first_unread = None;
    while h.at + step * 600 <= day8 + day {
        let t = h.at + step * 600;
        let unread = look(t, Some(&h));
        if unread && first_unread.is_none() {
            first_unread = Some(t);
        }
        // the page the watcher would hold at this look, from the newest event the node sent so far
        if t == day8 || t == day8 + day {
            let newest = told.borrow().last().copied();
            assert!(
                disk_attention_page_open(newest, t),
                "day {}: the page closed, the last telling was {:?} (told at {:?})",
                (t - h.at) / day,
                newest.map(|n| (t - n) / 3600),
                told.borrow()
                    .iter()
                    .map(|x| (x - h.at) / 3600)
                    .collect::<Vec<_>>()
            );
        }
        step += 1;
    }
    let first = first_unread.expect("a day of silence is a finding");
    // init's last file counts as a reading for a day (`sample`), and the monitor finds a day of silence after
    // the last look that held one: about two days after the file was written
    assert!(
        first >= h.at + 2 * day - 1800 && first <= h.at + 2 * day,
        "the finding begins a day after the last look with a reading: {} h",
        (first - h.at) / 3600
    );
    // told when it began and again every 12 hours, never two tellings of one look, never a gap past 12 h
    assert!(told.borrow().len() >= 15, "{:?}", told.borrow());
    for pair in told.borrow().windows(2) {
        let gap = pair[1] - pair[0];
        assert!(
            (NO_READING_AGAIN.to_i64()..=NO_READING_AGAIN.to_i64() + 600).contains(&gap),
            "tellings {} h apart",
            gap / 3600
        );
    }
    // before this: the one telling of the change, and the page was gone a day later
    let only_the_first = told.borrow().first().copied();
    assert!(
        !disk_attention_page_open(only_the_first, day8),
        "a single telling would have closed the page by day 8 (the old behaviour)"
    );
    // a reading returns: the disk is no longer told, and the page closes a day after the last telling
    let fresh = DiskHealth {
        at: day8 + day + 600,
        ..health(0, false)
    };
    let before = told.borrow().len();
    assert!(
        !look(day8 + day + 600, Some(&fresh)),
        "a reading ends the finding"
    );
    for k in 1..=200 {
        look(day8 + day + 600 + k * 600, Some(&fresh));
    }
    assert_eq!(
        told.borrow().len(),
        before,
        "nothing is told once a reading is back"
    );
}

/// ARCH30-3: a disk looks gone from the stat of its directory (process mode) or its sysfs entry. Not there is gone;
/// a stat that fails with the disk's own error (EIO, ELOOP, ENOTDIR) is gone for this look - an OutNow finding, the
/// safe side; a shortage of the server's own (EMFILE, ENFILE, ENOMEM, EINTR) is no verdict about the disk
/// (X-DELTA-NODE5-9's principle: `is_dir()` read it as "vanished" and the monitor advised a drain). Through
/// `read_raw`, the one place that makes the flag. (The shortage cell is a pin: the old call cannot be planted.)
#[test]
fn x_arch30_3_a_shortage_of_the_server_is_not_a_vanished_disk() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = disk("azlin-data3", "ZL0003", "t3");
    d.dir = dir.path().to_path_buf();
    assert!(
        !read_raw(1, "pk", &d, true, None).vanished,
        "a folder that is there"
    );
    d.dir = dir.path().join("none");
    assert!(
        read_raw(1, "pk", &d, true, None).vanished,
        "a folder that is gone"
    );
    // a link to itself (ELOOP): the disk does not answer
    let looped = dir.path().join("looped");
    std::os::unix::fs::symlink("looped", &looped).unwrap();
    d.dir = looped;
    assert!(
        read_raw(1, "pk", &d, true, None).vanished,
        "a stat that fails with the disk's own error"
    );
    // the server's own shortage: planted on a folder that is there
    d.dir = dir.path().to_path_buf();
    for (errno, what) in [(24, "EMFILE"), (23, "ENFILE"), (12, "ENOMEM"), (4, "EINTR")] {
        let planted = crate::util::present::fault::plant_errno(&d.dir, errno);
        assert!(
            !read_raw(1, "pk", &d, true, None).vanished,
            "{what}: no verdict about the disk"
        );
        assert_eq!(planted.fired(), 1, "{what}");
    }
    let planted = crate::util::present::fault::plant(&d.dir);
    assert!(
        read_raw(1, "pk", &d, true, None).vanished,
        "EIO is the disk's"
    );
    assert_eq!(planted.fired(), 1);
}

/// RED when an operator's burn-in overwrites a disk while two maps are in dispute, or when he does not hear why it is refused.
#[test]
fn no_disk_is_emptied_during_a_dispute() {
    let dispute = crate::s3d::store::shard::a_dispute();
    let (status, why) = may_empty(&MayDelete::No(dispute)).unwrap_err();
    assert_eq!(status, 409);
    for part in [
        "2 signed maps have the number 2",
        "azctl map settle",
        "give it again afterwards",
    ] {
        assert!(why.contains(part), "{part}: {why}");
    }
    assert_eq!(may_empty(&MayDelete::Yes), Ok(()));
}
