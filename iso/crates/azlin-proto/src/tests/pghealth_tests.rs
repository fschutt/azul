//! The shared rules of repair, scrub, maintenance and the operator's check.

use std::collections::BTreeSet;

use crate::hwcheck::{Level, Row};
use crate::pghealth::*;
use crate::placement::map::{ClusterMap, Dc, Disk, DiskState, Rule, Server};
use crate::placement::{Placer, PG_COUNT};

fn one_server(disks: u32) -> ClusterMap {
    let mut m = ClusterMap::first("t", Rule::ONE_SERVER, 0);
    m.dcs.push(Dc {
        id: 1,
        name: "dc1".into(),
        metro: String::new(),
    });
    m.servers.push(Server {
        id: 1,
        dc: 1,
        name: "s1".into(),
        sign_pubkey: String::new(),
        state: Default::default(),
        cluster_addr: String::new(),
        public_url: String::new(),
    });
    for id in 1..=disks {
        m.disks.push(Disk {
            id,
            server: 1,
            tag: format!("t{id}"),
            capacity_gb: 16_000,
            state: DiskState::In,
            weight_milli: 1000,
        });
    }
    m
}

fn full() -> Histogram {
    let mut h = Histogram::default();
    for _ in 0..PG_COUNT {
        h.add(6);
    }
    h
}

#[test]
fn a_pg_counts_by_its_worst_chunk_and_histograms_add_up() {
    let mut h = Histogram::default();
    assert_eq!(h.worst(), None, "nothing counted");
    h.add(6);
    h.add(5);
    h.add(4);
    h.add(9);
    assert_eq!(h.pgs, [0, 0, 0, 0, 1, 1, 2], "more than 6 counts as 6");
    assert_eq!(h.total(), 4);
    assert_eq!(h.below(6), 2);
    assert_eq!(h.below(5), 1);
    assert_eq!(h.worst(), Some(4));
    assert!(!h.complete());
    let mut other = Histogram::default();
    other.add(3);
    h.merge(&other);
    assert_eq!(h.worst(), Some(3));
    assert_eq!(h.total(), 5);
    assert!(full().complete());
}

#[test]
fn a_pg_s_priority_follows_the_shards_its_worst_chunk_has_left() {
    assert_eq!(Priority::of_shards(0), Priority::Lost);
    assert_eq!(Priority::of_shards(3), Priority::Lost);
    assert_eq!(Priority::of_shards(4), Priority::Critical);
    assert_eq!(Priority::of_shards(5), Priority::Degraded);
    assert_eq!(Priority::of_shards(6), Priority::Backfill);
    assert!(Priority::Lost < Priority::Critical);
    assert!(Priority::Critical < Priority::Degraded);
    assert!(Priority::Degraded < Priority::Home);
    assert!(Priority::Home < Priority::Backfill);
    assert!(Priority::Backfill < Priority::Balance);
    assert!(Priority::Balance < Priority::Scrub);
}

#[test]
fn the_least_redundant_pg_goes_first_then_the_one_with_most_bytes_at_risk() {
    let t = |pg, priority, bytes_at_risk| Task {
        pg,
        priority,
        bytes_at_risk,
    };
    let mut tasks = vec![
        t(1, Priority::Degraded, 100),
        t(2, Priority::Backfill, 10_000),
        t(3, Priority::Critical, 5),
        t(4, Priority::Degraded, 900),
        t(5, Priority::Critical, 50),
        t(6, Priority::Degraded, 900),
    ];
    order(&mut tasks);
    let pgs: Vec<u32> = tasks.iter().map(|t| t.pg).collect();
    assert_eq!(pgs, vec![5, 3, 4, 6, 1, 2]);
}

#[test]
fn background_work_takes_half_the_disk_while_users_are_active_and_most_of_it_when_idle() {
    let mut b = TimeBucket::new(0);
    assert_eq!(
        b.take(0, 1_000_000, ACTIVE_SHARE_PERMILLE),
        2_000_000,
        "a second of work at half the disk waits two seconds"
    );
    assert_eq!(b.take(2_000_000, 0, ACTIVE_SHARE_PERMILLE), 0, "paid off");
    let mut idle = TimeBucket::new(0);
    assert_eq!(idle.take(0, 900_000, IDLE_SHARE_PERMILLE), 1_000_000);
    let mut burst = TimeBucket::new(5_000_000);
    assert_eq!(
        burst.take(0, 1_000_000, ACTIVE_SHARE_PERMILLE),
        0,
        "a full bucket lets a short job start at once"
    );
    let mut back = TimeBucket::new(0);
    back.take(10_000_000, 0, ACTIVE_SHARE_PERMILLE);
    assert_eq!(
        back.take(5_000_000, 0, ACTIVE_SHARE_PERMILLE),
        0,
        "a clock that goes back refills nothing and breaks nothing"
    );
    let mut none = TimeBucket::new(0);
    assert!(
        none.take(0, 1_000, 0) <= MAX_WAIT_US,
        "a share of 0 waits at most the cap, then asks again"
    );
}

#[test]
fn a_disk_s_cost_is_its_seeks_plus_its_bytes_at_its_measured_rate() {
    let hdd = DiskSpeed::HDD;
    let mib = 1u64 << 20;
    let one = hdd.cost_us(crate::units::ByteSize::new(mib), 1);
    let seek = 1_000_000 / u64::from(hdd.iops);
    let transfer = mib * 1_000_000 / hdd.seq_bytes_per_sec;
    assert_eq!(one, seek + transfer);
    assert_eq!(hdd.cost_us(crate::units::ByteSize::ZERO, 0), 0);
    let link = DiskSpeed::link(1_250_000_000);
    assert_eq!(
        link.cost_us(crate::units::ByteSize::new(1_250_000_000), 0),
        1_000_000,
        "a link is a disk without seeks"
    );
    let broken = DiskSpeed {
        seq_bytes_per_sec: 0,
        iops: 0,
    };
    assert!(
        broken.cost_us(crate::units::ByteSize::new(mib), 1) > 0,
        "no division by zero"
    );
}

#[test]
fn the_eta_is_the_bytes_left_at_the_current_rate() {
    assert_eq!(eta_secs(0, 0), Some(crate::units::Secs::ZERO));
    assert_eq!(eta_secs(1000, 0), None, "no rate, no estimate");
    assert_eq!(eta_secs(1000, 100), Some(crate::units::Secs::new(10)));
    assert_eq!(
        eta_secs(1001, 100),
        Some(crate::units::Secs::new(11)),
        "rounded up"
    );
}

#[test]
fn a_disk_goes_into_maintenance_only_when_every_pg_is_whole_and_no_pg_shares_another_unavailable_disk(
) {
    let map = one_server(12);
    let placements = Placer::new(&map).all().expect("placeable");
    let none = BTreeSet::new();
    assert_eq!(
        may_start_maintenance(
            3,
            &placements,
            &none,
            &full(),
            Some(crate::units::Secs::new(60))
        ),
        Ok(())
    );
    let mut five = full();
    five.pgs[6] -= 1;
    five.pgs[5] += 1;
    let refused = may_start_maintenance(
        3,
        &placements,
        &none,
        &five,
        Some(crate::units::Secs::new(60)),
    );
    assert!(refused.is_err(), "a PG at 5 of 6 blocks maintenance");
    let stale = may_start_maintenance(
        3,
        &placements,
        &none,
        &full(),
        Some(crate::units::Secs::hours(2)),
    );
    assert!(stale.is_err(), "an old survey proves nothing");
    let unknown = may_start_maintenance(3, &placements, &none, &full(), None);
    assert!(unknown.is_err(), "no survey yet");
    let other: BTreeSet<u32> = [7].into_iter().collect();
    let shared = may_start_maintenance(
        3,
        &placements,
        &other,
        &full(),
        Some(crate::units::Secs::new(60)),
    );
    assert!(
        shared.is_err(),
        "on one server disks 3 and 7 share PGs: only one of them may be away"
    );
    let unused = one_server(12);
    let mut grown = unused.clone();
    grown.disks.push(Disk {
        id: 13,
        server: 1,
        tag: "t13".into(),
        capacity_gb: 16_000,
        state: DiskState::New,
        weight_milli: 1000,
    });
    let p = Placer::new(&grown).all().expect("placeable");
    assert_eq!(
        may_start_maintenance(13, &p, &other, &full(), Some(crate::units::Secs::new(60))),
        Ok(()),
        "a disk no PG uses shares nothing"
    );
}

#[test]
fn the_night_window_wraps_around_midnight() {
    let at = |h: i64| h * 3600 + 17;
    assert!(in_window(at(3), 1, 5));
    assert!(!in_window(at(5), 1, 5), "the end hour is outside");
    assert!(!in_window(at(6), 1, 5));
    assert!(in_window(at(23), 22, 2));
    assert!(in_window(at(1), 22, 2));
    assert!(!in_window(at(12), 22, 2));
    assert!(in_window(at(12), 4, 4), "equal hours: the whole day");
    assert!(in_window(at(24 * 400 + 3), 1, 5), "any day");
}

fn shards(states: [ShardState; 6]) -> Vec<ShardSeen> {
    states
        .iter()
        .enumerate()
        .map(|(i, s)| ShardSeen {
            pos: i as u8,
            disk: Some(i as u32 + 1),
            state: *s,
        })
        .collect()
}

fn chunk(states: [ShardState; 6], parity_ok: Option<bool>) -> ChunkCheck {
    ChunkCheck {
        pg: 7,
        chunk: "00".repeat(16),
        shards: shards(states),
        parity_ok,
        chunk_hash_ok: parity_ok,
        catalog_ok: None,
        receipts_ok: None,
        fixed: Vec::new(),
    }
}

use crate::pghealth::ShardState::{Corrupt, Missing, Ok as Good};

#[test]
fn a_sampled_chunk_is_green_whole_amber_with_a_shard_missing_and_red_when_its_codeword_is_wrong() {
    let whole = chunk([Good; 6], Some(true));
    assert_eq!(whole.present(), 6);
    assert_eq!(whole.level(), Level::Green);
    let five = chunk([Good, Good, Missing, Good, Good, Good], Some(true));
    assert_eq!(five.present(), 5);
    assert_eq!(five.level(), Level::Amber);
    let corrupt = chunk([Good, Good, Good, Good, Corrupt, Good], Some(true));
    assert_eq!(corrupt.present(), 5, "a corrupt shard counts as missing");
    assert_eq!(corrupt.level(), Level::Amber);
    let wrong = chunk([Good; 6], Some(false));
    assert_eq!(wrong.level(), Level::Red, "parity that does not match");
    let three = chunk([Good, Missing, Missing, Good, Missing, Good], None);
    assert_eq!(three.level(), Level::Red, "fewer than 4 shards");
    let mut catalog = chunk([Good; 6], Some(true));
    catalog.catalog_ok = Some(false);
    assert_eq!(
        catalog.level(),
        Level::Red,
        "the object's chunk list disagrees"
    );
}

fn health(now: i64) -> PgHealth {
    PgHealth {
        at: now,
        epoch: Some(4),
        acting_pgs: PG_COUNT,
        histogram: full(),
        survey_at: Some(now - 60),
        disks: (1..=12)
            .map(|d| DiskHealth {
                disk: d,
                label: format!("azlin-data{d}"),
                condition: DiskCondition::In,
                light_scrub_at: Some(now - 3600),
                deep_scrub_at: Some(now - 86_400),
                deep_permille: 0,
                findings: 0,
                rebuilding_pgs: 0,
                compaction: None,
            })
            .collect(),
        ..PgHealth::default()
    }
}

fn input(now: i64) -> CheckInput {
    CheckInput {
        now,
        published_epoch: Some(4),
        servers: 1,
        nodes: vec![NodeCheck {
            node: 1,
            name: "ams1-s1".into(),
            epoch: Some(4),
            chunks: vec![chunk([Good; 6], Some(true)); 3],
            health: health(now),
            errors: Vec::new(),
        }],
        unreachable: Vec::new(),
        config: vec![(
            "ams1-s1".into(),
            vec![Row {
                id: "link".into(),
                level: Level::Green,
                title: "10 Gbit/s".into(),
                detail: String::new(),
                fix: String::new(),
            }],
        )],
        smart: Vec::new(),
        smart_unread: None,
        smart_disks: 1,
        unread: Vec::new(),
        offsite_lag_secs: Some(crate::units::Secs::new(120)),
        offsite_unreadable: None,
    }
}

fn row<'a>(a: &'a Assessment, id: &str) -> &'a Row {
    a.rows
        .iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no row {id}: {:?}", a.rows))
}

const NOW: i64 = 1_800_000_000;

/// REVIEW28 C2-19: `azctl check` turned a SMART read or a server's configuration check that failed
/// into an empty list, and an empty list into a green "No SMART warnings": GREEN about things nobody
/// looked at. What could not be read is amber, with its words, and never green.
#[test]
fn c2_19_a_smart_read_that_failed_is_amber_and_never_no_warnings() {
    let mut i = input(NOW);
    i.smart_unread = Some("turso: 500".into());
    let a = assess(&i);
    assert!(a.verdict >= Level::Amber, "{:?}", a.rows);
    assert_eq!(row(&a, "smart").level, Level::Amber);
    assert!(
        a.rows
            .iter()
            .all(|r| !r.title.contains("No SMART warnings")),
        "{:?}",
        a.rows
    );
    assert!(row(&a, "smart").detail.contains("turso: 500"));
    // flags that did read keep their level
    i.smart = vec![SmartFlag {
        node: "n1".into(),
        disk: "sda".into(),
        level: Level::Red,
        what: "3 pending sectors".into(),
    }];
    assert_eq!(row(&assess(&i), "smart").level, Level::Red);
}

#[test]
fn c2_19_things_the_command_could_not_read_have_a_row_of_their_own() {
    let mut i = input(NOW);
    i.unread = vec!["the configuration check of s2 (500)".into()];
    let a = assess(&i);
    assert_eq!(row(&a, "unread").level, Level::Amber);
    assert!(
        row(&a, "unread").title.contains("s2"),
        "{:?}",
        row(&a, "unread")
    );
    assert_eq!(a.verdict, Level::Amber);
    // nothing unread: no such row, and green as before
    let a = assess(&input(NOW));
    assert!(a.rows.iter().all(|r| r.id != "unread"));
    assert_eq!(row(&a, "smart").title, "No SMART warnings");
    assert_eq!(a.verdict, Level::Green);
}

#[test]
fn a_healthy_stage_zero_server_is_green_with_its_reasons() {
    let a = assess(&input(NOW));
    assert_eq!(a.verdict, Level::Green, "{:?}", a.rows);
    assert_eq!(row(&a, "chunks").level, Level::Green);
    assert_eq!(row(&a, "redundancy").level, Level::Green);
    assert_eq!(row(&a, "epochs").level, Level::Green);
    assert_eq!(row(&a, "ams1-s1/link").level, Level::Green);
    assert!(a.histogram.complete());
    assert_eq!(a.histogram.total(), u64::from(PG_COUNT));
}

#[test]
fn a_pg_at_four_of_six_for_over_an_hour_is_red() {
    let mut i = input(NOW);
    let h = &mut i.nodes[0].health;
    h.histogram.pgs[6] -= 1;
    h.histogram.pgs[4] += 1;
    h.at_risk_since = Some(NOW - 600);
    assert_eq!(
        row(&assess(&i), "redundancy").level,
        Level::Amber,
        "ten minutes: being repaired"
    );
    i.nodes[0].health.at_risk_since = Some(NOW - 2 * 3600);
    let a = assess(&i);
    assert_eq!(row(&a, "redundancy").level, Level::Red);
    assert_eq!(a.verdict, Level::Red);
}

#[test]
fn lost_chunks_a_bad_codeword_or_a_silent_node_are_red() {
    let mut lost = input(NOW);
    lost.nodes[0].health.lost_chunks = 2;
    assert_eq!(row(&assess(&lost), "redundancy").level, Level::Red);
    let mut bad = input(NOW);
    bad.nodes[0].chunks.push(chunk([Good; 6], Some(false)));
    assert_eq!(row(&assess(&bad), "chunks").level, Level::Red);
    let mut silent = input(NOW);
    silent.unreachable.push("ams1-s2".into());
    assert_eq!(row(&assess(&silent), "nodes").level, Level::Red);
}

#[test]
fn a_node_on_an_older_epoch_a_paused_repair_or_an_old_deep_scrub_is_amber() {
    let mut behind = input(NOW);
    behind.published_epoch = Some(5);
    assert_eq!(row(&assess(&behind), "epochs").level, Level::Amber);
    let mut paused = input(NOW);
    paused.nodes[0].health.paused = true;
    assert_eq!(row(&assess(&paused), "repair").level, Level::Amber);
    let mut old = input(NOW);
    old.nodes[0].health.disks[3].deep_scrub_at = Some(NOW - 40 * 86_400);
    assert_eq!(row(&assess(&old), "scrub").level, Level::Amber);
    let mut never = input(NOW);
    never.nodes[0].health.disks[3].deep_scrub_at = None;
    assert_eq!(row(&assess(&never), "scrub").level, Level::Amber);
    let mut found = input(NOW);
    found.nodes[0].health.disks[1].findings = 3;
    assert_eq!(row(&assess(&found), "scrub").level, Level::Amber);
}

#[test]
fn the_off_site_copy_an_hour_behind_is_red_and_unknown_on_one_server_is_amber() {
    let mut late = input(NOW);
    late.offsite_lag_secs = Some(crate::units::Secs::hours(2));
    assert_eq!(row(&assess(&late), "offsite").level, Level::Red);
    let mut unknown = input(NOW);
    unknown.offsite_lag_secs = None;
    assert_eq!(row(&assess(&unknown), "offsite").level, Level::Amber);
    let mut three = input(NOW);
    three.servers = 3;
    three.offsite_lag_secs = None;
    let a = assess(&three);
    assert!(
        a.rows.iter().all(|r| r.id != "offsite"),
        "three servers need no copy"
    );
}

/// REVIEW28 B4-3: versions the copier set aside are not in the copy; the check says so even when
/// the copy is not behind.
#[test]
fn b4_3_versions_the_copier_set_aside_are_an_amber_row_on_one_server() {
    let mut i = input(NOW);
    i.offsite_unreadable = Some(0);
    assert!(
        assess(&i).rows.iter().all(|r| r.id != "offsite-set-aside"),
        "none set aside"
    );
    i.offsite_unreadable = Some(2);
    let a = assess(&i);
    let r = row(&a, "offsite-set-aside");
    assert_eq!(r.level, Level::Amber);
    assert!(
        r.title.contains("2 object(s) are not in the off-site copy"),
        "{r:?}"
    );
    assert_eq!(row(&a, "offsite").level, Level::Green, "the lag is fine");
    assert_ne!(a.verdict, Level::Green);
    i.servers = 3;
    assert!(
        assess(&i).rows.iter().all(|r| r.id != "offsite-set-aside"),
        "three servers need no copy"
    );
}

#[test]
fn a_compacting_disk_and_smart_flags_show_with_their_disk() {
    let mut i = input(NOW);
    i.nodes[0].health.disks[2].condition = DiskCondition::Compacting;
    i.nodes[0].health.disks[2].compaction = Some(CompactProgress {
        permille: 420,
        started_at: NOW - 3600,
        status: "running".into(),
    });
    i.smart.push(SmartFlag {
        node: "ams1-s1".into(),
        disk: "azlin-data5".into(),
        level: Level::Amber,
        what: "3 pending sectors".into(),
    });
    let a = assess(&i);
    let c = row(&a, "maintenance");
    assert_eq!(c.level, Level::Amber);
    assert!(c.title.contains("42 %"), "{}", c.title);
    assert!(c.title.contains("read via parity"), "{}", c.title);
    assert_eq!(row(&a, "smart").level, Level::Amber);
    assert!(row(&a, "smart").detail.contains("azlin-data5"));
}

#[test]
fn the_cluster_histogram_is_the_sum_of_the_nodes_and_a_gap_is_amber() {
    let mut i = input(NOW);
    let mut second = i.nodes[0].clone();
    second.node = 2;
    second.name = "ams1-s2".into();
    let mut half = Histogram::default();
    for _ in 0..10 {
        half.add(6);
    }
    second.health.histogram = half;
    i.nodes[0].health.histogram.pgs[6] -= 20;
    i.nodes.push(second);
    let a = assess(&i);
    assert_eq!(a.histogram.total(), u64::from(PG_COUNT) - 10);
    assert_eq!(
        row(&a, "redundancy").level,
        Level::Amber,
        "10 PGs nobody surveyed"
    );
}

// ---- K5: no evidence is never green (TESTREVIEW27) ------------------------------------------------

/// A node that could not check part of its groups reports errors; the verdict says so instead of
/// reading the rest as the whole.
#[test]
fn a_node_that_could_not_check_a_group_is_not_green() {
    let mut i = input(NOW);
    assert_eq!(assess(&i).verdict, Level::Green, "setup");
    i.nodes[0]
        .errors
        .push("PG 17: a disk did not list its shards".into());
    let a = assess(&i);
    let r = row(&a, "node_errors");
    assert_ne!(r.level, Level::Green);
    assert!(r.title.contains("PG 17"), "{r:?}");
    assert_ne!(a.verdict, Level::Green, "K5: a check with errors is green");
}

/// A histogram from a survey an hour old (or none) says nothing about now.
#[test]
fn a_survey_older_than_the_check_window_is_not_green() {
    for survey_at in [Some(NOW - 3600), None] {
        let mut i = input(NOW);
        i.nodes[0].health.survey_at = survey_at;
        let a = assess(&i);
        assert_eq!(
            row(&a, "survey").level,
            Level::Amber,
            "K5: survey {survey_at:?}"
        );
        assert_ne!(
            a.verdict,
            Level::Green,
            "K5: survey {survey_at:?} reads green"
        );
    }
}

/// No sampled chunk verifies nothing: "0 sampled chunks verified" was green.
#[test]
fn no_sampled_chunk_is_not_green() {
    let mut i = input(NOW);
    i.nodes[0].chunks.clear();
    let a = assess(&i);
    assert_eq!(
        row(&a, "chunks").level,
        Level::Amber,
        "K5: no sample is green"
    );
    assert_ne!(a.verdict, Level::Green);
}

/// Groups at 4 of 6 since a time nobody reported may be past the page: red, never "0 min".
#[test]
fn four_of_six_without_a_start_time_is_red() {
    let mut i = input(NOW);
    let h = &mut i.nodes[0].health;
    h.histogram.pgs[6] -= 1;
    h.histogram.pgs[4] += 1;
    h.at_risk_since = None;
    let a = assess(&i);
    assert_eq!(
        row(&a, "redundancy").level,
        Level::Red,
        "K5: 4 of 6 for an unknown time is amber: {:?}",
        row(&a, "redundancy")
    );
}

/// ARCH27 K8 PATTERN (`health.rs` pghealth::assess against the operator's now): a node's
/// `at_risk_since` and scrub stamps are on its own clock, and were read against this computer's.
/// A node two hours behind with a group at risk for ten minutes paged red at once, and one two
/// hours ahead with a group at risk for three hours stayed amber. Each stamp is read against the
/// time its node took the report (`health.at`).
#[test]
fn k8_a_node_s_stamps_are_read_on_its_own_clock_not_the_operator_s() {
    let at_risk = |offset: i64, for_secs: i64| {
        let mut i = input(NOW);
        let h = &mut i.nodes[0].health;
        *h = health(NOW + offset);
        h.histogram.pgs[6] -= 1;
        h.histogram.pgs[4] += 1;
        h.at_risk_since = Some(NOW + offset - for_secs);
        row(&assess(&i), "redundancy").level
    };
    assert_eq!(
        at_risk(-2 * 3600, 600),
        Level::Amber,
        "two hours behind, ten minutes"
    );
    assert_eq!(
        at_risk(2 * 3600, 3 * 3600),
        Level::Red,
        "two hours ahead, three hours"
    );
    assert_eq!(at_risk(0, 2 * 3600), Level::Red);
    // a deep scrub a day ago on a node 40 days behind is not late
    let mut i = input(NOW);
    i.nodes[0].health = health(NOW - 40 * 86_400);
    let a = assess(&i);
    assert!(
        a.rows
            .iter()
            .all(|r| r.id != "scrub" || r.level == Level::Green),
        "a scrub a day old on the node's clock is late on this one: {:?}",
        a.rows
    );
}

/// REVIEW28 P2-13: the "survey" row compared the node's `survey_at` (its own clock) with this
/// computer's now, in the function whose other stamps are read against the time of the node's report.
/// A node 40 minutes behind that surveys every few minutes was never green, and one 2 hours ahead whose
/// survey stopped 90 minutes ago passed as fresh (a negative age).
#[test]
fn p2_13_the_survey_stamp_is_read_on_the_nodes_own_clock() {
    let survey_row = |offset: i64, age: i64| {
        let mut i = input(NOW);
        i.nodes[0].health = health(NOW + offset);
        i.nodes[0].health.survey_at = Some(NOW + offset - age);
        assess(&i).rows.into_iter().find(|r| r.id == "survey")
    };
    assert!(
        survey_row(-40 * 60, 60).is_none(),
        "40 minutes behind, surveyed a minute ago"
    );
    assert!(
        survey_row(2 * 3600, 60).is_none(),
        "2 hours ahead, surveyed a minute ago"
    );
    let late = survey_row(2 * 3600, 90 * 60).expect("2 hours ahead, surveyed 90 minutes ago");
    assert_eq!(late.level, Level::Amber);
    assert!(late.title.contains("90 min ago"), "{}", late.title);
    for offset in [-40 * 60, 0, 2 * 3600] {
        let stale = survey_row(offset, 31 * 60).expect("31 minutes since the survey");
        assert!(
            stale.title.contains("31 min ago"),
            "{offset}: {}",
            stale.title
        );
    }
}

/// X-AR3-N8: `smart_level = max().unwrap_or(Level::Green)` and "No SMART warnings" for an empty list: a read
/// that found no disk at all - no snapshot reached the check - was a green verdict about nothing. Green needs
/// a disk whose snapshot was read and raised no flag; none read is amber with its words, and a read that
/// failed is still its own row (C2-19).
#[test]
fn x_ar3_n8_a_read_that_found_no_disk_is_no_reading_never_green() {
    let mut i = input(NOW);
    i.smart_disks = 0;
    let a = assess(&i);
    assert_eq!(row(&a, "smart").level, Level::Amber, "{:?}", a.rows);
    assert_eq!(row(&a, "smart").title, "No SMART snapshot was read");
    assert!(a.verdict >= Level::Amber, "{:?}", a.rows);
    assert!(
        a.rows.iter().all(|r| r.title != "No SMART warnings"),
        "{:?}",
        a.rows
    );
    // one disk read and no flag: green, with its evidence
    i.smart_disks = 3;
    let a = assess(&i);
    assert_eq!(row(&a, "smart").level, Level::Green);
    assert_eq!(row(&a, "smart").title, "No SMART warnings");
    assert_eq!(a.verdict, Level::Green, "{:?}", a.rows);
    // a flag keeps its level whatever the count of disks says
    i.smart = vec![SmartFlag {
        node: "n1".into(),
        disk: "sda".into(),
        level: Level::Red,
        what: "3 pending sectors".into(),
    }];
    i.smart_disks = 0;
    assert_eq!(row(&assess(&i), "smart").level, Level::Red);
}

/// REVIEW28 C4-3: the log of the ORDER a repair healed its groups in joins the groups of one
/// priority into a run, opens a run where the priority changes, records nothing for a group that
/// rebuilt no shard, and is bounded: a full log keeps its first runs, which are the start of the
/// order a check judges.
#[test]
fn c4_3_a_repair_order_joins_runs_of_one_priority_and_is_bounded() {
    let mut order = Vec::new();
    RepairRun::push(&mut order, Priority::Critical, 2);
    RepairRun::push(&mut order, Priority::Critical, 2);
    RepairRun::push(&mut order, Priority::Degraded, 1);
    RepairRun::push(&mut order, Priority::Degraded, 0);
    assert_eq!(
        order,
        vec![
            RepairRun {
                priority: Priority::Critical,
                groups: 2,
                shards: 4
            },
            RepairRun {
                priority: Priority::Degraded,
                groups: 1,
                shards: 1
            },
        ],
        "a group that rebuilt nothing is no entry"
    );
    // alternating priorities: one run each up to the bound
    let mut long = Vec::new();
    for i in 0..MAX_REPAIR_RUNS {
        let priority = if i % 2 == 0 {
            Priority::Critical
        } else {
            Priority::Degraded
        };
        RepairRun::push(&mut long, priority, 1);
    }
    assert_eq!(long.len(), MAX_REPAIR_RUNS);
    assert_eq!(long[0].priority, Priority::Critical);
    assert!(long.iter().all(|r| r.groups == 1 && r.shards == 1));
    // a full log keeps its first runs: a group of another priority than the last run's is dropped...
    let last = long.last().map(|r| r.priority).expect("runs");
    let other = if last == Priority::Critical {
        Priority::Degraded
    } else {
        Priority::Critical
    };
    let before = long.clone();
    RepairRun::push(&mut long, other, 5);
    assert_eq!(long, before, "no room for a run of its own");
    // ...and one of the last run's priority still joins it (the bound is on runs)
    RepairRun::push(&mut long, last, 3);
    assert_eq!(long.len(), MAX_REPAIR_RUNS);
    assert_eq!(long.last().map(|r| (r.groups, r.shards)), Some((2, 4)));
}

/// `repair_order` is additive: an older node's document has none and still reads (empty: no order
/// to judge, which a check must not take for a good one), and a report with none does not send
/// the key, so a node that rolled back reads what a new one sent.
#[test]
fn c4_3_the_repair_order_is_additive_in_the_report() {
    let none = serde_json::to_value(health(1_000)).expect("a report serializes");
    assert!(
        none.get("repair_order").is_none(),
        "an empty log is not sent: {none}"
    );
    let older: PgHealth =
        serde_json::from_value(none).expect("a report from before the field still reads");
    assert!(older.repair_order.is_empty());
    let mut h = health(1_000);
    h.repair_order = vec![RepairRun {
        priority: Priority::Critical,
        groups: 3,
        shards: 6,
    }];
    let sent = serde_json::to_value(&h).expect("a report serializes");
    assert_eq!(
        sent["repair_order"],
        serde_json::json!([{"priority": "critical", "groups": 3, "shards": 6}])
    );
    let back: PgHealth = serde_json::from_value(sent).expect("the report reads back");
    assert_eq!(back, h);
}
