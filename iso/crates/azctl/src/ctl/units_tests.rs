//! ARCH27 RF8 (class K8) in azctl: sizes and day counts the operator writes are read exactly
//! into their unit types, and what does not fit is refused at the command line.

use azlin_proto::units::{ByteSize, Days};
use clap::Parser;

use super::Cli;

/// K8 PATTERN (`parse_size` through f64, `C/ctl/control.rs:1502`): `8.2GB` was 8,199,999,999
/// bytes and `4.35TB` a byte short; a size past i64 became i64::MAX and was taken.
#[test]
fn k8_parse_size_reads_a_quota_exactly_and_refuses_one_past_the_database() {
    let size = |s: &str| super::control::parse_size(s).map(ByteSize::get).ok();
    assert_eq!(size("8.2GB"), Some(8_200_000_000));
    assert_eq!(size("4.35TB"), Some(4_350_000_000_000));
    assert_eq!(size("12TiB"), Some(12 << 40));
    assert_eq!(size("100GB"), Some(100_000_000_000));
    assert_eq!(size("20000000TB"), None, "past u64");
    assert_eq!(size("-1GB"), None);
    let past_sql = super::control::parse_size("10000000TB").and_then(super::control::quota_column);
    assert!(past_sql.is_err(), "{past_sql:?}: 10^19 bytes is past i64");
    assert_eq!(
        super::control::quota_column(ByteSize::gb(100)).ok(),
        Some(ByteSize::gb(100))
    );
}

/// K8 PATTERN (`days * 86_400` on supplied values: incident.rs:622, payments.rs, mod.rs) and
/// K8-6's operator side: a day count past 100 years or below 0 is refused when the command is
/// read. `--days 106751991167301` wrapped `now - days * 86_400` (or panicked in a debug build);
/// `--retention-days 9223372036854775807` went into the signed bucket row.
#[test]
fn k8_6_a_day_count_past_100_years_is_refused_when_the_command_is_read() {
    let parse =
        |args: &[&str]| Cli::try_parse_from(std::iter::once("azctl").chain(args.iter().copied()));
    for bad in [
        &["incident", "list", "--days", "106751991167301"][..],
        &["incident", "list", "--days", "-1"],
        &["audit", "--days", "9223372036854775807"],
        &["payments", "list", "--days", "36526"],
        &["finance", "evidence", "--days", "99999999999"],
        &[
            "bucket",
            "create",
            "--name",
            "d-x",
            "--retention-days",
            "9223372036854775807",
        ],
        &["bucket", "set", "d-x", "--retention-days", "-14"],
    ] {
        assert!(parse(bad).is_err(), "{bad:?} was taken");
    }
    for good in [
        &["incident", "list", "--days", "7"][..],
        &["audit", "--days", "36525"],
        &["bucket", "create", "--name", "d-x", "--retention-days", "0"],
        &["bucket", "set", "d-x", "--retention-days", "30"],
    ] {
        assert!(parse(good).is_ok(), "{good:?} was refused");
    }
    // the defaults are still days
    let cli = parse(&["bucket", "create", "--name", "d-x"]).ok();
    let shown = format!("{:?}", cli.map(|c| c.cmd));
    assert!(shown.contains(&format!("{:?}", Days::new(14))), "{shown}");
}

/// K8-4: a bucket move and an archive import sent a big object in fixed 64 MiB parts, while S3
/// takes at most 10,000: an object over 625 GiB needed part 10,001, so its bucket could never move
/// and an archive holding it could never be imported. The part grows with the object now, and the
/// parts still cover it exactly.
#[test]
fn k8_4_a_move_or_an_import_of_an_object_over_625_gib_keeps_to_10000_parts() {
    let gib = 1u64 << 30;
    let old_parts = |size: u64| size.div_ceil(64 << 20);
    assert_eq!(old_parts(625 * gib + 1), 10_001, "the old loop's last part");
    for size in [
        (64 << 20) + 1,
        625 * gib,
        625 * gib + 1,
        1024 * gib,
        5 * 1024 * gib,
    ] {
        let plan = super::fleet::part_plan("k", ByteSize::new(size), super::archive::PART)
            .unwrap_or_else(|e| panic!("{size}: {e}"));
        assert!(plan.parts <= 10_000, "{size}: {plan:?}");
        assert!(plan.part >= super::archive::PART, "{plan:?}");
        let covered: u64 = (0..plan.parts)
            .filter_map(|i| plan.range(i))
            .map(|(_, len)| len.get())
            .sum();
        assert_eq!(covered, size, "{plan:?}");
    }
    assert!(
        super::fleet::part_plan("k", ByteSize::new(5 * 1024 * gib + 1), super::archive::PART)
            .is_err()
    );
}

/// K8 PATTERN (`C/ctl/mod.rs:6697`): `offsite announce --as-of` took any number as unix seconds,
/// so milliseconds named a moment 50,000 years on; and an RFC 3339 time lost its offset.
#[test]
fn k8_as_of_takes_seconds_or_rfc_3339_and_refuses_milliseconds() {
    assert_eq!(super::as_of_secs("1790000000"), Some(1_790_000_000));
    assert_eq!(super::as_of_secs("1790000000000"), None, "milliseconds");
    assert_eq!(super::as_of_secs("-5"), None);
    assert_eq!(
        super::as_of_secs("2026-10-31T12:00:00+02:00"),
        super::as_of_secs("2026-10-31T10:00:00Z")
    );
    assert!(super::as_of_secs("2026-10-31T10:00:00Z").is_some());
    assert_eq!(super::as_of_secs("soon"), None);
}

/// K8 PATTERN (`C/ctl/ops.rs:717, 1546`, the node list): a node's heartbeat age was this
/// computer's clock minus the node's own stamp, so a computer ahead (or a node behind) showed live
/// nodes down. `Ctl::statuses` reads the control database's clock beside the rows, and the age is
/// taken on it.
#[test]
fn k8_a_node_s_heartbeat_age_is_read_on_the_control_database_s_clock() {
    use azlin_proto::hrana::{Rows, Value};
    let db_now = 1_790_000_000;
    // the node's clock is 3,000 s behind; the database took its heartbeat 30 s ago
    let rows = Rows {
        cols: ["node_id", "ready", "reported_at", "received_at", "db_now"]
            .iter()
            .map(|c| c.to_string())
            .collect(),
        rows: vec![vec![
            Value::Integer(1),
            Value::Integer(1),
            Value::Integer(db_now - 3_030),
            Value::Integer(db_now - 30),
            Value::Integer(db_now),
        ]],
        ..Default::default()
    };
    let st = rows
        .first()
        .map(azlin_proto::control::rows::row_status)
        .expect("a row");
    assert_eq!(st.heard_age, Some(azlin_proto::units::Secs::new(30)));
    // whatever this computer's clock says
    assert_eq!(st.age_at(db_now + 600), Some(30));
    let node = azlin_proto::control::Node {
        id: 1,
        block_id: 1,
        slot: 0,
        name: "n1".into(),
        sign_pubkey: String::new(),
        mesh_id: String::new(),
        box_pubkey: String::new(),
        cluster_addr: String::new(),
        public_url: String::new(),
        desired_release: None,
        created_at: 0,
        ipv4: None,
        ipv6: None,
        site: None,
        datacenter: None,
        profile: None,
    };
    let row = super::ops::node_row(
        &node,
        Some(&st),
        db_now + 600,
        azlin_proto::units::Secs::new(120),
    );
    assert_eq!(row.state, "up", "a live node behind in time is up");
    // a row read without the database's clock: the old reading, against `now`
    let plain = azlin_proto::control::NodeStatus {
        heard_age: None,
        ..st.clone()
    };
    assert_eq!(plain.age_at(db_now), Some(3_030));
}

/// TESTREVIEW27 (report 6, on 7cd68889): the test above fed `row_status` rows that held `db_now`
/// already, so `Ctl::statuses` reading without it (`select * from node_status`) stayed green.
/// Here it reads a control database: a node 3,000 s behind whose heartbeat the database took 30 s
/// ago is 30 s old on the database's clock, and its clock is 3,000 s off.
#[test]
fn k8_9_statuses_read_the_heartbeat_age_on_db_now() {
    let dir = tempfile::tempdir().unwrap();
    super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let now = azlin_proto::control::DB_NOW_SQL;
        ctl.client
            .execute(
                &format!(
                    "insert into node_status (node_id, ready, received_at, reported_at) \
                     values (1, 1, {now} - 30, {now} - 3030)"
                ),
                vec![],
            )
            .await
            .unwrap();
        let st = ctl.statuses().await.unwrap();
        let st = st.first().expect("the row");
        let age = st.heard_age.map(|a| a.get());
        assert!(
            matches!(age, Some(30 | 31)),
            "the age on the database's clock (a second may pass between write and read): {age:?}"
        );
        let heard = azlin_proto::control::Heard::new(
            st.received_at.unwrap() + 30,
            st.received_at,
            st.reported_at,
        );
        assert_eq!(heard.clock_offset(), Some(-3_000));
    });
}
