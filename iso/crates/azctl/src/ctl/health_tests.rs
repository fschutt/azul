//! The pure parts of `azctl check` and `azctl repair status`.

use super::*;
use azlin_proto::placement::fixture;
use azlin_proto::placement::map::{Dc, Disk, DiskState, Rule, Server};

fn row(node: &str, disk: &str, state: &str, pending: i64, temp: Option<i64>) -> DiskRow {
    DiskRow {
        node: node.into(),
        node_id: 1,
        disk: disk.into(),
        state: state.into(),
        pending: Some(pending),
        reallocated: Some(0),
        temp_c: temp,
        power_on_hours: Some(1000),
        io_errors: 0,
        at: 0,
        score: 0,
    }
}

/// REVIEW28 C2-19: the disks read that failed is not an empty list of flags: the check's input
/// says why, and the verdict is amber about SMART, not the green of "No SMART warnings".
#[test]
fn c2_19_a_failed_disks_read_reaches_the_verdict_as_unread_not_as_no_warnings() {
    let (flags, unread, disks) = smart_input(Err("turso: 500".into()));
    assert!(flags.is_empty());
    assert_eq!(unread.as_deref(), Some("turso: 500"));
    assert_eq!(disks, 0);
    let (flags, unread, disks) = smart_input(Ok(vec![row("s1", "azlin-data3", "failed", 0, None)]));
    assert_eq!(flags.len(), 1);
    assert_eq!(unread, None);
    assert_eq!(disks, 1);
    // X-AR3-N8: a read that found no disk has no flags and no failure, and the verdict still cannot be
    // green: it carries how many disks were read (none), which `assess` judges
    let (flags, unread, disks) = smart_input(Ok(Vec::new()));
    assert!(flags.is_empty() && unread.is_none() && disks == 0);
    let healthy = smart_input(Ok(vec![row("s1", "azlin-data1", "ok", 0, Some(35))]));
    assert_eq!(
        (healthy.0.len(), healthy.1.is_none(), healthy.2),
        (0, true, 1)
    );
}

#[test]
fn smart_flags_name_what_is_wrong_and_a_failed_disk_is_red() {
    let rows = vec![
        row("s1", "azlin-data1", "ok", 0, Some(35)),
        row("s1", "azlin-data2", "ok", 3, Some(35)),
        row("s1", "azlin-data3", "failed", 0, None),
        row("s1", "azlin-data4", "ok", 0, Some(60)),
    ];
    let f = smart_flags(&rows);
    assert_eq!(f.len(), 3, "a healthy disk is not flagged: {f:?}");
    assert_eq!(
        (f[0].disk.as_str(), f[0].level),
        ("azlin-data2", Level::Amber)
    );
    assert!(f[0].what.contains("3 pending sectors"));
    assert_eq!(f[1].level, Level::Red);
    assert!(f[1].what.contains("failed"));
    assert!(f[2].what.contains("60 °C"));
}

fn doc(rows: Vec<Row>) -> CheckDoc {
    let verdict = azlin_proto::hwcheck::worst(&rows);
    CheckDoc {
        cluster: "eu1".into(),
        at: azlin_proto::units::UnixSecs::new(0),
        epoch: Some(3),
        verdict,
        rows,
        histogram: Histogram::default(),
        nodes: Vec::new(),
        unreachable: Vec::new(),
        sample: 20,
        pg: None,
        deep: false,
    }
}

fn r(id: &str, level: Level, title: &str) -> Row {
    Row {
        id: id.into(),
        level,
        title: title.into(),
        detail: format!("{title}: why"),
        fix: if level == Level::Green {
            String::new()
        } else {
            format!("{title}: what to do")
        },
    }
}

#[test]
fn the_check_text_leads_with_the_verdict_and_explains_what_is_not_green() {
    let t = check_text(&doc(vec![
        r("chunks", Level::Green, "20 chunks verified"),
        r("scrub", Level::Amber, "1 disk late"),
    ]));
    let first = t.lines().next().unwrap();
    assert!(
        first.contains("map epoch 3") && first.contains("AMBER"),
        "{first}"
    );
    assert!(t.contains("[ok  ] 20 chunks verified"));
    assert!(
        !t.contains("20 chunks verified: why"),
        "a green row is one line"
    );
    assert!(t.contains("[WARN] 1 disk late"));
    assert!(t.contains("fix: 1 disk late: what to do"));
    let green = check_text(&doc(vec![r("chunks", Level::Green, "ok")]));
    assert!(green
        .lines()
        .next()
        .unwrap()
        .contains("GREEN - everything is OK"));
}

fn three_servers() -> ClusterMap {
    let mut m = fixture::first("eu1", Rule::THREE_SERVERS, 0);
    m.dcs.push(Dc {
        id: 1,
        name: "ams1".into(),
        metro: String::new(),
    });
    for s in 1..=3u32 {
        m.servers.push(Server {
            id: s,
            dc: 1,
            name: format!("s{s}"),
            ..fixture::server(s, 1)
        });
        for k in 0..4u32 {
            let id = (s - 1) * 4 + k + 1;
            m.disks.push(Disk {
                id,
                server: s,
                tag: format!("t{id}"),
                capacity_gb: 16_000,
                state: DiskState::In,
                weight_milli: 1000,
            });
        }
    }
    m
}

#[test]
fn a_named_group_is_checked_by_the_server_of_its_first_position() {
    let m = three_servers();
    let placer = Placer::new(&m);
    for pg in [0u32, 7, 999, 16_383] {
        let first = placer.place(pg).unwrap().disks[0];
        let server = m.disk(first).unwrap().server;
        assert_eq!(acting_server(&m, pg), Some(server));
    }
    assert_eq!(acting_server(&m, 16_384), None, "no such group");
}

#[test]
fn repair_status_says_settled_or_how_long_it_takes() {
    let mut d = RepairStatusDoc {
        cluster: "eu1".into(),
        epoch: Some(3),
        nodes: Vec::new(),
        backlog: BTreeMap::new(),
        bytes_left: 0,
        rate: 0,
        eta_secs: Some(azlin_proto::units::Secs::ZERO),
        paused: Vec::new(),
        settled: true,
    };
    assert!(repair_status_text(&d).contains("every placement group is whole and in place"));
    // no node has work, and one of them has not looked since a server came back
    d.settled = false;
    let t = repair_status_text(&d);
    assert!(t.contains("not known yet"), "{t}");
    d.bytes_left = 4_000_000_000;
    d.rate = 100_000_000;
    d.eta_secs = Some(azlin_proto::units::Secs::new(40));
    d.backlog.insert(Priority::Critical, 2);
    d.backlog.insert(Priority::Backfill, 30);
    d.paused.push("s2".into());
    let t = repair_status_text(&d);
    assert!(t.contains("critical  2 groups"), "{t}");
    assert!(t.contains("backfill  30 groups"), "{t}");
    assert!(t.contains("paused on s2"));
    let critical = t.find("critical").unwrap();
    let backfill = t.find("backfill").unwrap();
    assert!(critical < backfill, "the most urgent first");
}
