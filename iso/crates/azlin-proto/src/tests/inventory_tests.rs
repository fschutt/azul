//! The node's hardware report, disk admission, the burn-in gate and the configuration check.

use std::collections::BTreeMap;

use crate::hwcheck::{self, Context, Level};
use crate::inventory::{
    admit, admit_model, age_weight_milli, disk_tag, BurnInRecord, BurnInResult, DiskRole, InvDisk,
    Inventory, InventoryRow, Nic, SmartSummary, Verdict,
};
use crate::keys::Seed;
use crate::placement::gate::{self, Evidence, GateRefusal};
use crate::placement::map::{ClusterMap, Dc, Disk, DiskState, Rule, Server};

fn clean_smart(hours: u64) -> SmartSummary {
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

fn hdd(seed: &Seed, i: usize, model: &str) -> InvDisk {
    InvDisk {
        tag: disk_tag(seed, &format!("SER{i:04}")),
        dev: format!("sd{}", (b'a' + i as u8) as char),
        model: model.to_string(),
        firmware: "PCGNW232".into(),
        size_bytes: 16_000_000_000_000,
        rotational: true,
        zoned: "none".into(),
        transport: "sata".into(),
        raid_virtual: false,
        trim: Some(false),
        smart: Some(clean_smart(20_000)),
        role: DiskRole::Data,
    }
}

/// The stage-0 box as it should be: 12 x 16 TB Ultrastar, a 240 GB SSD, 10 Gbit/s, 64 GB ECC.
fn t640(seed: &Seed) -> Inventory {
    let mut disks: Vec<InvDisk> = (0..12)
        .map(|i| hdd(seed, i, "WDC WUH721816ALE6L4"))
        .collect();
    disks.push(InvDisk {
        tag: disk_tag(seed, "SSD0001"),
        dev: "sdm".into(),
        model: "INTEL SSDSC2KB240G8".into(),
        firmware: String::new(),
        size_bytes: 240_000_000_000,
        rotational: false,
        zoned: "none".into(),
        transport: "sata".into(),
        raid_virtual: false,
        trim: Some(true),
        smart: Some(clean_smart(100)),
        role: DiskRole::Ssd,
    });
    Inventory {
        node_id: 4,
        reported_at: 1_760_000_000,
        release: "v1.4.0".into(),
        boot_slot: Some("a".into()),
        process_mode: false,
        virtual_disks: false,
        disks,
        nics: vec![Nic {
            name: "eno1".into(),
            speed_mbps: Some(10_000),
            up: true,
        }],
        ram_bytes: 64_000_000_000,
        ecc: Some(true),
        cpus: 16,
        clock_synced: Some(true),
        firewall: Some(true),
        arch: Some("x86".into()),
        cpu_level: Some("v4".into()),
        devices: vec![
            "1000:0097 1028:1f45 0107 mpt3sas".into(),
            "14e4:165f 1028:0716 0200 tg3".into(),
        ],
    }
}

/// The node reports every storage controller and NIC with the driver bound to it: one without a
/// driver, or devices other than the server's profile's, is red, and holds the disks back.
#[test]
fn an_unbound_storage_controller_is_a_red_check_row() {
    let seed = Seed([4; 32]);
    let mut inv = t640(&seed);
    let level = |rows: &[hwcheck::Row], id: &str| rows.iter().find(|r| r.id == id).map(|r| r.level);
    let rows = hwcheck::check(&inv, &Context::default());
    assert_eq!(level(&rows, "pci"), Some(Level::Green));
    assert!(hwcheck::blocks_confirm(&rows).is_none());
    inv.devices[0] = "1000:0097 1028:1f45 0107 -".into();
    let rows = hwcheck::check(&inv, &Context::default());
    assert_eq!(level(&rows, "pci"), Some(Level::Red));
    assert!(hwcheck::blocks_confirm(&rows).is_some());
    inv.devices.clear();
    assert_eq!(
        level(&hwcheck::check(&inv, &Context::default()), "pci"),
        None,
        "nothing reported, nothing judged"
    );
}

#[test]
fn a_server_whose_devices_differ_from_its_profile_is_not_confirmed() {
    let seed = Seed([4; 32]);
    let inv = t640(&seed);
    let level = |rows: &[hwcheck::Row], id: &str| rows.iter().find(|r| r.id == id).map(|r| r.level);
    let same = "1000:0097 1028:1f45 0107 mpt3sas\n14e4:165f 1028:0716 0200 tg3\n";
    let rows = hwcheck::check(
        &inv,
        &Context {
            profile_devices: Some(same),
            ..Context::default()
        },
    );
    assert_eq!(level(&rows, "profile"), Some(Level::Green));
    let other = "1000:005d 1028:1f49 0104 megaraid_sas\n14e4:165f 1028:0716 0200 tg3\n";
    let rows = hwcheck::check(
        &inv,
        &Context {
            profile_devices: Some(other),
            ..Context::default()
        },
    );
    let r = rows.iter().find(|r| r.id == "profile").unwrap();
    assert_eq!(r.level, Level::Red);
    assert!(
        r.title.contains("megaraid_sas") && r.title.contains("mpt3sas"),
        "{}",
        r.title
    );
    assert!(hwcheck::blocks_confirm(&rows).is_some());
}

#[test]
fn a_disk_tag_hides_the_serial_and_only_the_node_can_make_it() {
    let a = Seed([1; 32]);
    let b = Seed([2; 32]);
    let t = disk_tag(&a, "ZL2ABCDE");
    assert_eq!(t.len(), 16);
    assert!(!t.contains("ZL2"));
    assert_eq!(t, disk_tag(&a, " ZL2ABCDE "), "stable");
    assert_ne!(
        t,
        disk_tag(&b, "ZL2ABCDE"),
        "another node's key gives another tag"
    );
}

#[test]
fn a_reported_inventory_counts_only_with_the_nodes_signature() {
    let seed = Seed([7; 32]);
    let inv = t640(&seed);
    let row = InventoryRow::sign(&seed, &inv, Some("sealed".into())).expect("signs");
    let pubkey = crate::b64(seed.identity().verifying_key().as_bytes());
    assert_eq!(row.verify(&pubkey).expect("verifies"), inv);
    let mut forged = row.clone();
    forged.body = forged
        .body
        .replace("\"ram_bytes\":64000000000", "\"ram_bytes\":640000000000");
    assert!(forged.verify(&pubkey).is_err(), "a changed body");
    let mut swapped = row.clone();
    swapped.serials_sealed = Some("other".into());
    assert!(
        swapped.verify(&pubkey).is_err(),
        "the sealed serials are signed too"
    );
    let other = crate::b64(Seed([8; 32]).identity().verifying_key().as_bytes());
    assert!(row.verify(&other).is_err(), "another node's key");
}

/// K5 (TESTREVIEW27 inventory_tests.rs:184): a SMART summary that reads but says nothing about
/// the disk's health (no overall status, no defect counter: a SAS disk that answers only its
/// temperature page) is refused. Before the fix it was admitted as clean, at the weight of a new
/// disk.
#[test]
fn a_readable_smart_that_reports_no_counters_is_not_admitted_as_clean() {
    let seed = Seed([3; 32]);
    let good = hdd(&seed, 0, "WDC WUH721816ALE6L4");
    assert!(
        matches!(admit(&good, false), Verdict::Admit { .. }),
        "setup: the clean disk is admitted"
    );
    let mut silent = good.clone();
    silent.smart = Some(SmartSummary {
        readable: true,
        temp_c: Some(34),
        ..SmartSummary::default()
    });
    match admit(&silent, false) {
        Verdict::Refuse { why } => assert!(why.contains("nothing says"), "{why}"),
        other => panic!("K5: a SMART summary without a health word was admitted: {other:?}"),
    }
    // one counter or the overall status is evidence: judged by it as before
    let mut status_only = silent.clone();
    if let Some(s) = status_only.smart.as_mut() {
        s.passed = Some(true);
    }
    assert!(matches!(admit(&status_only, false), Verdict::Admit { .. }));
    let mut counter_only = silent.clone();
    if let Some(s) = counter_only.smart.as_mut() {
        s.reallocated = Some(0);
    }
    assert!(matches!(admit(&counter_only, false), Verdict::Admit { .. }));
}

#[test]
fn smr_desktop_and_failing_disks_are_refused_with_the_reason() {
    let seed = Seed([3; 32]);
    let good = hdd(&seed, 0, "WDC WUH721816ALE6L4");
    assert_eq!(admit(&good, false), Verdict::Admit { weight_milli: 858 });
    let refused = |d: &InvDisk| matches!(admit(d, false), Verdict::Refuse { .. });
    assert!(
        refused(&hdd(&seed, 1, "WDC WD40EFAX-68JH4N1")),
        "a known SMR model"
    );
    let mut zoned = good.clone();
    zoned.zoned = "host-managed".into();
    assert!(refused(&zoned));
    let mut dm_smr = good.clone();
    dm_smr.trim = Some(true);
    assert!(refused(&dm_smr), "a spinning disk with TRIM");
    assert!(refused(&hdd(&seed, 2, "ST4000VN008-2DR166")), "a NAS model");
    let mut pending = good.clone();
    pending.smart.as_mut().expect("smart").pending = Some(8);
    assert!(refused(&pending));
    let mut few = good.clone();
    few.smart.as_mut().expect("smart").reallocated = Some(4);
    assert!(!refused(&few), "a few reallocated sectors are tolerated");
    let mut blind = good.clone();
    blind.smart = None;
    assert!(refused(&blind), "no SMART");
    let mut volume = good.clone();
    volume.raid_virtual = true;
    assert!(refused(&volume), "a RAID volume");
    assert_eq!(age_weight_milli(0), 1000);
    assert_eq!(age_weight_milli(70_000), 500);
    assert_eq!(age_weight_milli(200_000), 500, "age is never a refusal");
}

/// TESTREVIEW27 (inventory_tests.rs:184): each SMART refusal fires exactly at its limit and says
/// why - overall health failed, SMART not readable, more than 10 reallocated sectors (10 is
/// admitted, 11 is not), any pending, reported uncorrectable or offline uncorrectable sector -
/// so a limit raised or a check dropped is seen.
#[test]
fn each_smart_refusal_fires_at_its_limit_with_its_reason() {
    let seed = Seed([3; 32]);
    let good = hdd(&seed, 0, "WDC WUH721816ALE6L4");
    let with = |change: &dyn Fn(&mut SmartSummary)| {
        let mut d = good.clone();
        change(d.smart.as_mut().expect("smart"));
        admit(&d, false)
    };
    let refused_for = |v: Verdict| match v {
        Verdict::Refuse { why } => why,
        other => panic!("admitted: {other:?}"),
    };
    let cases: Vec<(&str, Box<dyn Fn(&mut SmartSummary)>, &str)> = vec![
        (
            "health",
            Box::new(|s| s.passed = Some(false)),
            "sda: SMART overall health failed",
        ),
        (
            "unreadable",
            Box::new(|s| s.readable = false),
            "SMART is not readable on sda",
        ),
        (
            "reallocated 11",
            Box::new(|s| s.reallocated = Some(11)),
            "sda: 11 reallocated sectors",
        ),
        (
            "pending 1",
            Box::new(|s| s.pending = Some(1)),
            "sda: 1 pending sectors",
        ),
        (
            "uncorrectable 1",
            Box::new(|s| s.uncorrectable = Some(1)),
            "sda: 1 reported uncorrectable errors",
        ),
        (
            "offline uncorrectable 1",
            Box::new(|s| s.offline_uncorrectable = Some(1)),
            "sda: 1 offline uncorrectable sectors",
        ),
    ];
    for (name, change, why) in &cases {
        let got = refused_for(with(change.as_ref()));
        assert!(got.contains(why), "{name}: {got}");
    }
    // at the limits: admitted, at the weight its age gives
    let weight = Verdict::Admit {
        weight_milli: age_weight_milli(20_000),
    };
    assert_eq!(
        with(&|s: &mut SmartSummary| s.reallocated = Some(10)),
        weight,
        "10 reallocated sectors"
    );
    assert_eq!(with(&|s: &mut SmartSummary| s.pending = Some(0)), weight);
    assert_eq!(
        with(&|s: &mut SmartSummary| s.uncorrectable = Some(0)),
        weight
    );
    assert_eq!(
        with(&|s: &mut SmartSummary| s.offline_uncorrectable = Some(0)),
        weight
    );
    assert_eq!(
        with(&|s: &mut SmartSummary| s.passed = None),
        weight,
        "a health it did not report is no refusal"
    );
}

/// TESTREVIEW27 (inventory_tests.rs:162): a signed report that names another node than its row,
/// a report over the 64 KiB cap, and one with more disks than a report holds are refused, each
/// signed by the right key (so only the check named refuses it).
#[test]
fn a_report_naming_another_node_too_long_or_too_many_disks_is_refused() {
    let seed = Seed([7; 32]);
    let pubkey = crate::b64(seed.identity().verifying_key().as_bytes());
    let inv = t640(&seed);
    // the body names node 5, the row node 4: signed as such by node 4's key
    let mut other = inv.clone();
    other.node_id = 5;
    let mut row = InventoryRow::sign(&seed, &other, None).expect("signs");
    row.node_id = 4;
    let body = row.body.clone();
    row.sig = crate::keys::ed::sign_b64(
        &seed.identity(),
        &crate::inventory::inventory_msg(4, row.reported_at, &body, None),
    );
    assert_eq!(
        row.verify(&pubkey).unwrap_err(),
        "the report names another node"
    );
    // more disks than a report holds, signed
    let mut many = inv.clone();
    while many.disks.len() <= crate::inventory::MAX_INV_DISKS {
        let i = many.disks.len();
        many.disks.push(hdd(&seed, i % 20, "WDC WUH721816ALE6L4"));
    }
    let row = InventoryRow::sign(&seed, &many, None).expect("signs");
    // P1-TS4: the size first. The refusal below is the disk bound's only while the report fits the
    // byte cap; when a disk record grows past it, the cap refuses first and this case would test
    // nothing (it used to be skipped silently by an `if`).
    assert!(
        row.body.len() <= crate::inventory::MAX_INVENTORY_BYTES.to_usize(),
        "{} disks are {} bytes, over the {} byte cap: the case for 'too many disks' needs smaller records",
        many.disks.len(),
        row.body.len(),
        crate::inventory::MAX_INVENTORY_BYTES.get()
    );
    let why = row.verify(&pubkey).unwrap_err();
    assert!(why.contains("disks"), "{why}");
    assert!(many.bounded().is_err(), "the bound itself");
    let mut fits = inv.clone();
    fits.disks.truncate(crate::inventory::MAX_INV_DISKS);
    assert!(fits.bounded().is_ok());
    // over the byte cap, signed
    let mut long = inv.clone();
    long.release = "v".repeat(crate::inventory::MAX_INVENTORY_BYTES.to_usize());
    let row = InventoryRow::sign(&seed, &long, None).expect("signs");
    let why = row.verify(&pubkey).unwrap_err();
    assert!(why.contains("longer than"), "{why}");
}

#[test]
fn the_configuration_check_is_green_for_the_box_the_design_assumes() {
    let seed = Seed([4; 32]);
    let rows = hwcheck::check(&t640(&seed), &Context::default());
    assert!(rows.iter().all(|r| r.level == Level::Green), "{rows:#?}");
    for id in [
        "ssd", "hba", "disks", "link", "ram", "clock", "firewall", "headroom", "release",
    ] {
        assert!(rows.iter().any(|r| r.id == id), "{id}");
    }
}

#[test]
fn the_configuration_check_names_each_problem_and_its_fix() {
    let seed = Seed([5; 32]);
    let mut inv = t640(&seed);
    inv.disks.retain(|d| d.role != DiskRole::Ssd);
    inv.nics[0].speed_mbps = Some(1000);
    inv.ram_bytes = 24_000_000_000;
    inv.clock_synced = Some(false);
    inv.firewall = None;
    inv.disks[0].raid_virtual = true;
    inv.release = "v1.3.0".into();
    let cx = Context {
        fill_permille: Some(790),
        current_release: Some("v1.4.0"),
        ..Context::default()
    };
    let rows = hwcheck::check(&inv, &cx);
    let level = |id: &str| rows.iter().find(|r| r.id == id).map(|r| r.level);
    assert_eq!(
        level("ssd"),
        Some(Level::Amber),
        "no SSD: indexes on the HDDs"
    );
    assert_eq!(level("hba"), Some(Level::Red));
    assert_eq!(
        level("link"),
        Some(Level::Red),
        "10 Gbit/s is a requirement"
    );
    assert_eq!(level("ram"), Some(Level::Red));
    assert_eq!(level("clock"), Some(Level::Red));
    assert_eq!(level("firewall"), Some(Level::Amber));
    assert_eq!(
        level("headroom"),
        Some(Level::Amber),
        "79 %: room for one dead disk"
    );
    assert_eq!(level("release"), Some(Level::Amber));
    assert!(rows
        .iter()
        .filter(|r| r.level != Level::Green)
        .all(|r| !r.fix.is_empty()));
    assert_eq!(hwcheck::worst(&rows), Level::Red);
}

#[test]
fn the_configuration_check_tells_whether_the_rule_can_be_met() {
    let seed = Seed([6; 32]);
    let inv = t640(&seed);
    let mut map = ClusterMap::first("eu1", Rule::ONE_SERVER, 0);
    map.dcs.push(Dc {
        id: 1,
        name: "ams1".into(),
        metro: "ams".into(),
    });
    map.servers.push(Server {
        id: 4,
        dc: 1,
        name: "ams1-s1".into(),
        sign_pubkey: String::new(),
        state: Default::default(),
        cluster_addr: String::new(),
        public_url: String::new(),
    });
    for (i, d) in inv.data_disks().take(5).enumerate() {
        map.disks.push(Disk {
            id: i as u32 + 1,
            server: 4,
            tag: d.tag.clone(),
            capacity_gb: 16_000,
            state: DiskState::In,
            weight_milli: 1000,
        });
    }
    let cx = Context {
        map: Some(&map),
        server: Some(4),
        ..Context::default()
    };
    let rule = |rows: &[hwcheck::Row]| rows.iter().find(|r| r.id == "rule").map(|r| r.level);
    assert_eq!(
        rule(&hwcheck::check(&inv, &cx)),
        Some(Level::Red),
        "5 disks cannot hold 6 shards"
    );
    map.disks.push(Disk {
        id: 6,
        server: 4,
        tag: "t6".into(),
        capacity_gb: 16_000,
        state: DiskState::In,
        weight_milli: 1000,
    });
    let cx = Context {
        map: Some(&map),
        server: Some(4),
        ..Context::default()
    };
    assert_eq!(rule(&hwcheck::check(&inv, &cx)), Some(Level::Green));
}

fn gate_map(seed: &Seed) -> ClusterMap {
    let mut m = ClusterMap::first("eu1", Rule::ONE_SERVER, 0);
    m.dcs.push(Dc {
        id: 1,
        name: "ams1".into(),
        metro: String::new(),
    });
    m.servers.push(Server {
        id: 4,
        dc: 1,
        name: "s4".into(),
        sign_pubkey: crate::b64(seed.identity().verifying_key().as_bytes()),
        state: Default::default(),
        cluster_addr: String::new(),
        public_url: String::new(),
    });
    m.disks.push(Disk {
        id: 1,
        server: 4,
        tag: disk_tag(seed, "SER0001"),
        capacity_gb: 16_000,
        state: DiskState::In,
        weight_milli: 1000,
    });
    m
}

fn record(seed: &Seed, serial: &str, result: BurnInResult) -> Evidence {
    let r = BurnInRecord {
        serial: serial.into(),
        tag: disk_tag(seed, "SER0001"),
        model: "WDC WUH721816ALE6L4".into(),
        capacity_bytes: 16_000_000_000_000,
        node_id: 4,
        run_id: "br_1".into(),
        started_at: 1,
        finished_at: 300_000,
        result,
        smart_before: clean_smart(10),
        smart_after: clean_smart(90),
        reason: String::new(),
    };
    let sig = r.sign(seed);
    Evidence { record: r, sig }
}

#[test]
fn the_plan_refuses_in_without_a_burn_in_record() {
    let seed = Seed([9; 32]);
    let m = gate_map(&seed);
    let serials = BTreeMap::from([(1, "SER0001".to_string())]);
    let stopped = gate::check(None, &m, &[], &serials);
    assert_eq!(stopped.len(), 1);
    assert_eq!(stopped[0].refusal, GateRefusal::NoRecord);
    let ok = gate::check(
        None,
        &m,
        &[record(&seed, "SER0001", BurnInResult::Passed)],
        &serials,
    );
    assert!(ok.is_empty(), "{ok:?}");
    // a disk that was In before is not asked again
    assert!(gate::check(Some(&m), &m, &[], &serials).is_empty());
}

#[test]
fn the_plan_refuses_a_record_for_another_serial() {
    let seed = Seed([10; 32]);
    let m = gate_map(&seed);
    let serials = BTreeMap::from([(1, "SER0001".to_string())]);
    let other = record(&seed, "SER9999", BurnInResult::Passed);
    let stopped = gate::check(None, &m, &[other], &serials);
    assert!(
        matches!(stopped[0].refusal, GateRefusal::OtherSerial { .. }),
        "{stopped:?}"
    );
    // a record another node signed for this tag does not count either
    let thief = Seed([11; 32]);
    let mut forged = record(&seed, "SER0001", BurnInResult::Passed);
    forged.sig = forged.record.sign(&thief);
    let stopped = gate::check(None, &m, &[forged], &serials);
    assert_eq!(stopped[0].refusal, GateRefusal::BadSignature);
    // no serial in the inventory: nothing can be matched
    let stopped = gate::check(
        None,
        &m,
        &[record(&seed, "SER0001", BurnInResult::Passed)],
        &BTreeMap::new(),
    );
    assert_eq!(stopped[0].refusal, GateRefusal::UnknownSerial);
}

#[test]
fn the_plan_refuses_a_failed_burn_in() {
    let seed = Seed([12; 32]);
    let m = gate_map(&seed);
    let serials = BTreeMap::from([(1, "SER0001".to_string())]);
    let mut failed = record(&seed, "SER0001", BurnInResult::Failed);
    failed.record.reason = "312 reads slower than 1 s".into();
    failed.sig = failed.record.sign(&seed);
    let stopped = gate::check(None, &m, &[failed], &serials);
    assert!(matches!(
        stopped[0].refusal,
        GateRefusal::NotPassed {
            result: BurnInResult::Failed,
            ..
        }
    ));
    assert!(stopped[0].refusal.to_string().contains("312 reads"));
}

/// A blank disk is judged by what it is before it is formatted: an SMR, desktop or RAID-volume
/// A process-mode directory is admitted as what it is, a directory; one a test made stand in for
/// a disk (a fake reading that names the disk's identity, so the node reports it as that disk) is
/// judged as that disk, as on a real server: a drive-managed SMR model is refused. A local VM's
/// virtual disks report what QEMU makes up and are admitted.
#[test]
fn a_directory_standing_in_for_a_disk_is_judged_as_that_disk() {
    let seed = Seed::generate();
    let mut node = t640(&seed);
    node.process_mode = true;
    let dir = InvDisk {
        model: "process-mode directory".into(),
        transport: "dir".into(),
        rotational: false,
        trim: None,
        smart: None,
        ..hdd(&seed, 0, "")
    };
    assert_eq!(node.admit_disk(&dir), Verdict::Admit { weight_milli: 1000 });
    let smr = hdd(&seed, 1, "WDC WD60EFAX-68JH4N1");
    match node.admit_disk(&smr) {
        Verdict::Refuse { why } => assert!(why.contains("SMR"), "{why}"),
        v => panic!("a stand-in for an SMR disk was admitted: {v:?}"),
    }
    let mut vm = t640(&seed);
    vm.virtual_disks = true;
    let qemu = InvDisk {
        trim: Some(true),
        ..hdd(&seed, 2, "QEMU HARDDISK")
    };
    assert_eq!(vm.admit_disk(&qemu), Verdict::Admit { weight_milli: 1000 });
}

/// K10 (TESTREVIEW27): the map counts a hardware disk by its size, rounded down to whole GB;
/// only a stand-in (a process-mode directory, or any disk of a node whose disks are virtual)
/// counts as the fixed 16 TB.
#[test]
fn k10_a_hardware_disk_counts_its_size_and_only_a_stand_in_counts_16_tb() {
    let seed = Seed::generate();
    let server = t640(&seed);
    let big = InvDisk {
        size_bytes: 18_000_999_999_999,
        ..hdd(&seed, 0, "WDC WUH721818ALE6L4")
    };
    assert_eq!(
        server.map_capacity_gb(&big),
        18_000,
        "its size, rounded down"
    );
    let small = InvDisk {
        size_bytes: 4_000_000_000_000,
        ..hdd(&seed, 1, "WDC WUH721816ALE6L4")
    };
    assert_eq!(server.map_capacity_gb(&small), 4_000);
    let dir = InvDisk {
        transport: "dir".into(),
        size_bytes: 64 * 1024 * 1024 * 1024,
        ..hdd(&seed, 2, "")
    };
    let stand_in = crate::inventory::STAND_IN_DISK_GB;
    assert_eq!(server.map_capacity_gb(&dir), stand_in, "a directory");
    let mut vm = t640(&seed);
    vm.virtual_disks = true;
    assert_eq!(
        vm.map_capacity_gb(&big),
        stand_in,
        "a VM's disk, whatever its size"
    );
    assert_ne!(stand_in, 18_000);
}

/// model is refused as at admission, but it has no SMART reading yet (init reads data disks), so
/// that part waits for the burn-in. A blank disk reports its role as blank.
#[test]
fn a_blank_disk_is_judged_by_its_model_before_it_is_formatted() {
    let seed = Seed::generate();
    let mut good = hdd(&seed, 0, "WDC WUH721816ALE6L4");
    good.smart = None;
    good.role = DiskRole::Blank;
    assert!(matches!(admit_model(&good), Verdict::Admit { .. }));
    assert!(
        matches!(admit(&good, false), Verdict::Refuse { .. }),
        "admission wants SMART"
    );
    let smr = InvDisk {
        model: "ST8000DM004".into(),
        ..good.clone()
    };
    assert!(matches!(admit_model(&smr), Verdict::Refuse { .. }));
    assert_eq!(
        serde_json::to_string(&DiskRole::Blank).unwrap(),
        "\"blank\""
    );
}

/// The RAM rule sizes memory by the data disks it serves (16 TB disks' indexes and caches). A
/// local VM's disks are a few GB of virtual disk each, so its 2 GB judged against twelve real
/// disks is no finding: `azctl check` on the stage 0 VM failed on it alone. The same report from
/// a server is Red.
#[test]
fn a_vm_s_ram_is_not_judged_by_the_disks_it_does_not_have() {
    let seed = Seed([3; 32]);
    let mut inv = t640(&seed);
    inv.ram_bytes = 2 * 1_000_000_000;
    inv.ecc = None;
    let ram = |inv: &Inventory| {
        hwcheck::check(inv, &Context::default())
            .into_iter()
            .find(|r| r.id == "ram")
            .map(|r| r.level)
    };
    assert_eq!(
        ram(&inv),
        Some(Level::Red),
        "a server with 2 GB for 12 disks"
    );
    inv.virtual_disks = true;
    assert_eq!(ram(&inv), Some(Level::Green), "a local VM");
}

/// A disk role a newer node reports and this reader does not know (as `blank` was to the
/// readers before it) does not cost the whole report: the disk reads as of an unknown role and
/// is no data disk, so `server confirm` and the checks leave it alone and judge the rest.
#[test]
fn a_disk_role_this_reader_does_not_know_leaves_the_rest_of_the_report_readable() {
    let seed = Seed([4; 32]);
    let inv = t640(&seed);
    let mut doc = serde_json::to_value(&inv).unwrap();
    doc["disks"][0]["role"] = serde_json::json!("tape-library");
    let back: Result<Inventory, _> = serde_json::from_value(doc);
    let back = back.expect("a report with a role from a newer release still reads");
    assert_eq!(back.disks.len(), inv.disks.len());
    assert_eq!(
        back.data_disks().count(),
        11,
        "the unknown disk is no data disk"
    );
    assert_ne!(back.disks[0].role, DiskRole::Data);
}
