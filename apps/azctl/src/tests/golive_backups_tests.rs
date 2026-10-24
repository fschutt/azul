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
            keep_days: 30,
        },
        last_drill: drill.map(|ok| DrillRecord {
            ok,
            ..DrillRecord::default()
        }),
        ..BackupsDoc::default()
    }
}

#[test]
fn backups_are_done_when_scheduled_recent_and_proven_to_restore() {
    crate::l10n::in_english();
    let now = 100 * DAY;
    assert_eq!(status(None, now).state, StepState::NeedsAction);
    assert_eq!(status(Some(&doc(false, Some(now), Some(true))), now).state, StepState::NeedsAction);
    assert_eq!(status(Some(&doc(true, None, Some(true))), now).state, StepState::NeedsAction);
    let old = status(Some(&doc(true, Some(now - 3 * DAY), Some(true))), now);
    assert_eq!(old.state, StepState::NeedsAction);
    assert!(!old.reason.starts_with("azctl-"), "{}", old.reason);
    assert_eq!(status(Some(&doc(true, Some(now - DAY), None)), now).state, StepState::NeedsAction);
    assert_eq!(status(Some(&doc(true, Some(now - DAY), Some(false))), now).state, StepState::NeedsAction);
    let done = status(Some(&doc(true, Some(now - DAY), Some(true))), now);
    assert_eq!(done.state, StepState::Done);
    assert!(done.reason.contains("03:30"), "{}", done.reason);
    let local = BackupsDoc {
        env: "dev".into(),
        ..BackupsDoc::default()
    };
    assert_eq!(status(Some(&local), now).state, StepState::NotNeeded);
}

#[test]
fn the_schedules_fields_are_a_time_of_day_and_days_and_blank_keeps_the_current() {
    crate::l10n::in_english();
    assert_eq!(schedule_input("04:15", "14", "03:30", 30), Ok(("04:15".to_string(), 14)));
    assert_eq!(schedule_input("", "", "03:30", 30), Ok(("03:30".to_string(), 30)));
    for (at, keep) in [("4:15", "14"), ("24:00", "14"), ("03:60", "14"), ("x", "14"), ("03:30", "0"), ("03:30", "many")] {
        let why = schedule_input(at, keep, "03:30", 30).unwrap_err();
        assert!(!why.starts_with("azctl-"), "{at} {keep}: {why}");
    }
    assert!(schedule_input("03:30", &(MAX_KEEP_DAYS + 1).to_string(), "03:30", 30).is_err());
}
