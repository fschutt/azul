//! Backups: the step's status (scheduled, recent, proven) and the schedule's fields.

use super::*;
use crate::golive::StepState;
use azctl::api::{BackupFile, DrillRecord, ScheduleState};

const DAY: i64 = 86_400;

fn doc(installed: bool, newest: Option<i64>, drill: Option<bool>) -> BackupsDoc {
    BackupsDoc {
        env: "trial".into(),
        files: newest
            .map(|day| BackupFile {
                name: "turso-trial-x.azlb".into(),
                day,
                here: true,
                ..BackupFile::default()
            })
            .into_iter()
            .collect(),
        schedule: ScheduleState {
            installed,
            at: "03:30".into(),
            keep: azctl::api::Days::new(30),
        },
        // a drill of the newest backup
        last_drill: drill.map(|ok| DrillRecord {
            ok,
            at: newest.unwrap_or(0) + 3_600,
            file: "turso-trial-x.azlb".into(),
            made_at: newest.unwrap_or(0),
            tables: 40,
        }),
        ..BackupsDoc::default()
    }
}

#[test]
fn backups_are_done_when_scheduled_recent_and_proven_to_restore() {
    let _words = crate::l10n::in_english();
    let now = 100 * DAY;
    assert_eq!(status(None, now).state, StepState::Unknown);
    assert_eq!(status(Some(&doc(false, Some(now), Some(true))), now).state, StepState::ToDo);
    assert_eq!(status(Some(&doc(true, None, Some(true))), now).state, StepState::ToDo);
    let old = status(Some(&doc(true, Some(now - 3 * DAY), Some(true))), now);
    assert_eq!(old.state, StepState::ToDo);
    assert!(!old.detail.starts_with("azctl-"), "{}", old.detail);
    assert_eq!(status(Some(&doc(true, Some(now - DAY), None)), now).state, StepState::ToDo);
    assert_eq!(status(Some(&doc(true, Some(now - DAY), Some(false))), now).state, StepState::ToDo);
    let done = status(Some(&doc(true, Some(now - DAY), Some(true))), now);
    assert_eq!(done.state, StepState::Done);
    assert!(done.detail.contains("03:30"), "{}", done.detail);
    let local = BackupsDoc {
        env: "dev".into(),
        ..BackupsDoc::default()
    };
    assert_eq!(status(Some(&local), now).state, StepState::NotNeeded);
}

#[test]
fn the_schedules_fields_are_a_time_of_day_and_days_and_blank_keeps_the_current() {
    let _words = crate::l10n::in_english();
    assert_eq!(schedule_input("04:15", "14", "03:30", 30), Ok(("04:15".to_string(), 14)));
    assert_eq!(schedule_input("", "", "03:30", 30), Ok(("03:30".to_string(), 30)));
    for (at, keep) in [("4:15", "14"), ("24:00", "14"), ("03:60", "14"), ("x", "14"), ("03:30", "0"), ("03:30", "many")] {
        let why = schedule_input(at, keep, "03:30", 30).unwrap_err();
        assert!(!why.starts_with("azctl-"), "{at} {keep}: {why}");
    }
    assert!(schedule_input("03:30", &(MAX_KEEP_DAYS + 1).to_string(), "03:30", 30).is_err());
}

/// TESTREVIEW27 (golive_backups_tests.rs:35): a default drill record (no file, made at 0) proved
/// "the newest restores", and so did a drill of an export months older than the newest.
#[test]
fn a_drill_of_an_older_export_does_not_prove_the_newest() {
    let _words = crate::l10n::in_english();
    let now = 100 * DAY;
    let with_drill = |drill: DrillRecord| BackupsDoc {
        last_drill: Some(drill),
        ..doc(true, Some(now - DAY), None)
    };
    let fresh = DrillRecord {
        ok: true,
        at: now - DAY + 3_600,
        file: "turso-trial-x.azlb".into(),
        made_at: now - DAY,
        tables: 40,
    };
    assert_eq!(status(Some(&with_drill(fresh.clone())), now).state, StepState::Done);
    let anonymous = DrillRecord {
        ok: true,
        ..DrillRecord::default()
    };
    assert_eq!(
        status(Some(&with_drill(anonymous)), now).state,
        StepState::ToDo,
        "a record naming no export proves nothing"
    );
    let month = DrillRecord {
        made_at: now - DAY - DRILL_MAX_AGE_DAYS * DAY,
        ..fresh.clone()
    };
    assert_eq!(status(Some(&with_drill(month)), now).state, StepState::Done, "a monthly drill");
    let older = DrillRecord {
        made_at: now - DAY - (DRILL_MAX_AGE_DAYS + 1) * DAY,
        ..fresh
    };
    let st = status(Some(&with_drill(older)), now);
    assert_eq!(st.state, StepState::ToDo);
    assert!(!st.detail.starts_with("azctl-"), "{}", st.detail);
}
