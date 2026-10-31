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
        Some(100_000_000_000)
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
