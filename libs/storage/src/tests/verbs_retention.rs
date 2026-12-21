//! Backup names and retention: the name of a backup, the keep rules, and a prune that removes only
//! objects this tool made.

use crate::{
    testing::TempDir,
    time::days_from_civil,
    verbs::{
        retention::{
            is_ours, list_backups, object_key, parse_name, parse_record, plan_prune, prune, record_key,
            Candidate, Decision, KeepPolicy, Whose, MAGIC,
        },
        Control, OpsErrorKind,
    },
    Drive, LocalDrive,
};

fn at(year: i64, month: u32, day: u32, hour: u32) -> u64 {
    days_from_civil(year, month, day) as u64 * 86_400 + u64::from(hour) * 3600
}

fn cand(set: &str, created: u64) -> Candidate {
    Candidate {
        key: object_key(set, created, "sql"),
        created,
        by: None,
        size: 0,
    }
}

fn kept(plan: &[Decision]) -> Vec<u64> {
    let mut times: Vec<u64> = plan.iter().filter(|d| d.keep).map(|d| d.created).collect();
    times.sort_unstable();
    times
}

#[test]
fn a_name_is_made_and_read_back() {
    let created = at(2026, 12, 9, 3) + 15 * 60;
    let key = object_key("backups/postgres-shop", created, "pgdump");
    assert_eq!(key, "backups/postgres-shop/20261209T031500Z.pgdump.azb");
    let name = parse_name(&key).unwrap();
    assert_eq!(name.set, "backups/postgres-shop");
    assert_eq!(name.created, created);
    assert_eq!(name.kind, "pgdump");
    assert_eq!(object_key("backups/x/", created, "sql"), "backups/x/20261209T031500Z.sql.azb");
}

#[test]
fn a_name_that_is_not_a_backup_name_is_not_read() {
    for key in [
        "20261209T031500Z.pgdump.azb",
        "set/20261209T031500Z.pgdump.zip",
        "set/20261209T031500Z.azb",
        "set/20261309T031500Z.sql.azb",
        "set/20260230T031500Z.sql.azb",
        "set/20261209T251500Z.sql.azb",
        "set/20261209t031500z.sql.azb",
        "set/20261209T031500Z.SQL.azb",
        "set/20261209T031500Z.waytoolongakindword.azb",
        "set/2026-12-09.dump",
        "set/",
        "",
    ] {
        assert_eq!(parse_name(key), None, "{key}");
    }
}

#[test]
fn a_policy_with_no_rule_is_refused() {
    let items = [cand("s", at(2026, 12, 1, 3))];
    let error = plan_prune(&items, &KeepPolicy::default()).unwrap_err();
    assert_eq!(error.kind, OpsErrorKind::Usage);
    assert!(error.message.contains("--keep-last"));
}

#[test]
fn the_newest_stays_whatever_the_rules_say() {
    let items = [cand("s", at(2026, 1, 1, 3)), cand("s", at(2026, 12, 1, 3))];
    let plan = plan_prune(&items, &KeepPolicy { yearly: 0, daily: 0, weekly: 0, monthly: 0, last: 1 }).unwrap();
    assert_eq!(kept(&plan), vec![at(2026, 12, 1, 3)]);
    assert_eq!(plan[0].reasons, vec!["newest".to_string(), "last".to_string()]);
    let one = plan_prune(&items[..1], &KeepPolicy { daily: 1, ..KeepPolicy::default() }).unwrap();
    assert!(one[0].keep);
}

#[test]
fn last_keeps_the_newest_n() {
    let items: Vec<Candidate> = (1..=6).map(|d| cand("s", at(2026, 12, d, 3))).collect();
    let plan = plan_prune(&items, &KeepPolicy { last: 3, ..KeepPolicy::default() }).unwrap();
    assert_eq!(kept(&plan), vec![at(2026, 12, 4, 3), at(2026, 12, 5, 3), at(2026, 12, 6, 3)]);
    assert!(plan[0].created > plan[5].created, "newest first");
}

#[test]
fn daily_keeps_the_newest_of_each_of_the_last_n_days_that_have_one() {
    let items = [
        cand("s", at(2026, 12, 9, 3)),
        cand("s", at(2026, 12, 9, 15)),
        cand("s", at(2026, 12, 8, 3)),
        cand("s", at(2026, 12, 7, 3)),
        cand("s", at(2026, 12, 5, 3)),
    ];
    let plan = plan_prune(&items, &KeepPolicy { daily: 3, ..KeepPolicy::default() }).unwrap();
    assert_eq!(kept(&plan), vec![at(2026, 12, 7, 3), at(2026, 12, 8, 3), at(2026, 12, 9, 15)]);
}

#[test]
fn weekly_counts_iso_weeks() {
    // 2026-12-09 and 12-08 are in week 50, 12-02 in week 49, 11-25 and 11-24 in week 48.
    let items = [
        cand("s", at(2026, 12, 9, 3)),
        cand("s", at(2026, 12, 8, 3)),
        cand("s", at(2026, 12, 2, 3)),
        cand("s", at(2026, 11, 25, 3)),
        cand("s", at(2026, 11, 24, 3)),
    ];
    let plan = plan_prune(&items, &KeepPolicy { weekly: 2, ..KeepPolicy::default() }).unwrap();
    assert_eq!(kept(&plan), vec![at(2026, 12, 2, 3), at(2026, 12, 9, 3)]);
}

#[test]
fn an_iso_week_crosses_the_new_year() {
    // 2027-01-01 (a Friday) and 2026-12-31 (a Thursday) are in the same ISO week, 53 of 2026.
    let items = [
        cand("s", at(2027, 1, 1, 10)),
        cand("s", at(2026, 12, 31, 10)),
        cand("s", at(2026, 12, 20, 10)),
    ];
    let plan = plan_prune(&items, &KeepPolicy { weekly: 2, ..KeepPolicy::default() }).unwrap();
    assert_eq!(kept(&plan), vec![at(2026, 12, 20, 10), at(2027, 1, 1, 10)]);
}

#[test]
fn monthly_and_yearly_keep_the_newest_of_each_period() {
    let items = [
        cand("s", at(2026, 12, 20, 3)),
        cand("s", at(2026, 12, 3, 3)),
        cand("s", at(2026, 11, 28, 3)),
        cand("s", at(2026, 11, 2, 3)),
        cand("s", at(2025, 12, 1, 3)),
        cand("s", at(2024, 5, 1, 3)),
    ];
    let monthly = plan_prune(&items, &KeepPolicy { monthly: 2, ..KeepPolicy::default() }).unwrap();
    assert_eq!(kept(&monthly), vec![at(2026, 11, 28, 3), at(2026, 12, 20, 3)]);
    let yearly = plan_prune(&items, &KeepPolicy { yearly: 2, ..KeepPolicy::default() }).unwrap();
    assert_eq!(kept(&yearly), vec![at(2025, 12, 1, 3), at(2026, 12, 20, 3)]);
}

#[test]
fn the_rules_add_up() {
    let items: Vec<Candidate> = (1..=20).map(|d| cand("s", at(2026, 11, d, 3))).collect();
    let policy = KeepPolicy { last: 2, daily: 3, weekly: 2, monthly: 1, yearly: 1 };
    let plan = plan_prune(&items, &policy).unwrap();
    let alone = |p: KeepPolicy| kept(&plan_prune(&items, &p).unwrap());
    let mut union: Vec<u64> = Vec::new();
    for p in [
        KeepPolicy { last: 2, ..KeepPolicy::default() },
        KeepPolicy { daily: 3, ..KeepPolicy::default() },
        KeepPolicy { weekly: 2, ..KeepPolicy::default() },
        KeepPolicy { monthly: 1, ..KeepPolicy::default() },
        KeepPolicy { yearly: 1, ..KeepPolicy::default() },
    ] {
        union.extend(alone(p));
    }
    union.sort_unstable();
    union.dedup();
    assert_eq!(kept(&plan), union);
    assert!(plan.iter().all(|d| d.keep == !d.reasons.is_empty()));
}

#[test]
fn an_empty_list_has_an_empty_plan() {
    assert_eq!(plan_prune(&[], &KeepPolicy { last: 1, ..KeepPolicy::default() }).unwrap(), Vec::new());
}

fn put_backup(drive: &LocalDrive, set: &str, created: u64) -> String {
    let key = object_key(set, created, "sql");
    let mut bytes = MAGIC.to_vec();
    bytes.extend_from_slice(b"\x01\x01\x00\x0c sealed bytes follow");
    drive.put(&key, &bytes).unwrap();
    key
}

#[test]
fn a_prune_removes_only_what_this_tool_made() {
    let root = TempDir::new("retention-drive");
    let drive = LocalDrive::new(root.path().to_path_buf());
    let set = "backups/shop";
    let mut ours = Vec::new();
    for day in 1..=5 {
        ours.push(put_backup(&drive, set, at(2026, 12, day, 3)));
    }
    let foreign = object_key(set, at(2026, 11, 1, 3), "sql");
    drive.put(&foreign, b"somebody else's file with a backup's name").unwrap();
    drive.put("backups/shop/notes.txt", b"hello").unwrap();
    drive.put("backups/other/20260101T030000Z.sql.azb", &MAGIC).unwrap();

    assert!(is_ours(&drive, &ours[0]).unwrap());
    assert!(!is_ours(&drive, &foreign).unwrap());
    assert!(!is_ours(&drive, "backups/shop/missing").unwrap());
    assert_eq!(list_backups(&drive, set).unwrap().len(), 6, "by name: the foreign file is listed");

    let policy = KeepPolicy { last: 2, ..KeepPolicy::default() };
    let dry = prune(&drive, set, &policy, Whose::Everyone, true, &Control::none()).unwrap();
    assert_eq!(dry.pruned.len(), 3);
    assert_eq!(dry.skipped_not_ours, vec![foreign.clone()]);
    assert_eq!(dry.kept.len(), 2);
    for key in &ours {
        assert!(drive.head(key).is_ok(), "a dry run removes nothing");
    }

    let done = prune(&drive, set, &policy, Whose::Everyone, false, &Control::none()).unwrap();
    assert_eq!(done.pruned.len(), 3);
    assert!(done.failed.is_empty());
    assert!(drive.head(&ours[0]).is_err() && drive.head(&ours[1]).is_err() && drive.head(&ours[2]).is_err());
    assert!(drive.head(&ours[3]).is_ok() && drive.head(&ours[4]).is_ok());
    assert!(drive.head(&foreign).is_ok(), "a file that is not ours stays");
    assert!(drive.head("backups/shop/notes.txt").is_ok());
    assert!(drive.head("backups/other/20260101T030000Z.sql.azb").is_ok(), "another set stays");
}

#[test]
fn a_prune_with_an_empty_policy_changes_nothing() {
    let root = TempDir::new("retention-empty");
    let drive = LocalDrive::new(root.path().to_path_buf());
    let key = put_backup(&drive, "backups/x", at(2026, 12, 1, 3));
    let error = prune(&drive, "backups/x", &KeepPolicy::default(), Whose::Everyone, false, &Control::none()).unwrap_err();
    assert_eq!(error.kind, OpsErrorKind::Usage);
    assert!(drive.head(&key).is_ok());
}

static ONE: &str = "00000000000000a1";
static TWO: &str = "00000000000000b2";

#[test]
fn a_record_says_which_server_made_a_backup() {
    let key = object_key("backups/shop", at(2026, 12, 9, 3), "pgdump");
    let record = record_key(&key, ONE).unwrap();
    assert_eq!(record, "backups/shop/20261209T030000Z.pgdump.00000000000000a1.by");
    assert_eq!(parse_record(&record), Some((key.clone(), ONE.to_string())));
    let folder = "backups/www/20261209T030000Z.dir.00000000000000a1.whole.refs";
    let backup = "backups/www/20261209T030000Z.dir.azb".to_string();
    assert_eq!(parse_record(folder), Some((backup, ONE.to_string())));
    assert_eq!(parse_name(&record), None, "a record is no backup");
    for bad in ["A1", "00000000000000A1", "00000000000000a1/x", ""] {
        assert_eq!(record_key(&key, bad), None, "{bad}");
    }
    for other in [
        key.as_str(),
        "backups/shop/notes.pgdump.00000000000000a1.by",
        "backups/shop/20261209T030000Z.pgdump.a1.by",
        "20261209T030000Z.pgdump.00000000000000a1.by",
        "backups/shop/20261209T030000Z.pgdump.00000000000000a1.x.y.by",
    ] {
        assert_eq!(parse_record(other), None, "{other}");
    }
}

/// The rules looked at every backup of a set: the newest one of a day was one server's, and the other
/// server's of that day was removed.
#[test]
fn a_run_counts_and_removes_the_backups_of_its_own_server() {
    let root = TempDir::new("retention-servers");
    let drive = LocalDrive::new(root.path().to_path_buf());
    let set = "backups/shop";
    let by = |day: u32, hour: u32, marks: &[&str]| {
        let key = put_backup(&drive, set, at(2026, 12, day, hour));
        for mark in marks {
            drive.put(&record_key(&key, mark).unwrap(), b"{}").unwrap();
        }
        key
    };
    let old = by(1, 3, &[]);
    let both = by(2, 3, &[ONE, TWO]);
    let ones = [by(3, 3, &[ONE]), by(4, 3, &[ONE])];
    let twos = [by(3, 4, &[TWO]), by(4, 4, &[TWO])];
    let there = |key: &String| drive.head(key).is_ok();
    let policy = KeepPolicy { daily: 1, ..KeepPolicy::default() };

    let run = |whose| prune(&drive, set, &policy, whose, false, &Control::none()).unwrap();
    let other_kind = run(Whose::Run { mark: ONE, kind: "pgdump" });
    assert_eq!((other_kind.pruned.len(), other_kind.left_alone.len()), (0, 6));
    let done = run(Whose::Run { mark: ONE, kind: "sql" });
    assert_eq!(done.pruned.iter().map(|d| &d.key).collect::<Vec<_>>(), [&ones[0]]);
    assert_eq!(done.left_alone.len(), 4);
    assert!(there(&ones[1]) && there(&old) && there(&both) && twos.iter().all(there));
    assert!(drive.head(&record_key(&ones[0], ONE).unwrap()).is_err(), "its record goes with it");

    // Each server's by itself, and those that are nobody's too.
    let all = run(Whose::Everyone);
    assert_eq!(all.pruned.iter().map(|d| &d.key).collect::<Vec<_>>(), [&old, &twos[0]]);
    assert!(there(&both) && there(&ones[1]) && there(&twos[1]));
    assert!(all.left_alone.is_empty());
}
