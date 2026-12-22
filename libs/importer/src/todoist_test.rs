use super::*;
use crate::{model::Kind, testing::Bed};

fn day_of(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

/// `2026-12-19` is a Saturday.
fn said(text: &str) -> String {
    match when(text, day_of("2026-12-19")) {
        None => "none".into(),
        Some(w) => {
            let time = w.time.map(|t| t.format(" %H:%M").to_string()).unwrap_or_default();
            let repeat = w.repeat.map(|r| format!(" every {} {}{:?}", r.every, r.unit.name(), r.weekdays)).unwrap_or_default();
            format!("{}{time}{repeat}", w.due)
        }
    }
}

#[test]
fn dates_in_english_and_german() {
    assert_eq!(said("2027-01-05"), "2027-01-05");
    assert_eq!(said("2027-01-05T09:30:00"), "2027-01-05 09:30");
    assert_eq!(said("tomorrow at 9am"), "2026-12-20 09:00");
    assert_eq!(said("morgen um 9:00 Uhr"), "2026-12-20 09:00");
    assert_eq!(said("friday"), "2026-12-25");
    assert_eq!(said("Samstag"), "2026-12-26");
    assert_eq!(said("5 Oct"), "2027-10-05");
    assert_eq!(said("Dec 24"), "2026-12-24");
    assert_eq!(said("5. Oktober 2028"), "2028-10-05");
    assert_eq!(said("24.12.2026"), "2026-12-24");
}

#[test]
fn repeats_in_english_and_german() {
    assert_eq!(said("every day"), "2026-12-19 every 1 day[]");
    assert_eq!(said("jeden Tag um 8:00"), "2026-12-19 08:00 every 1 day[]");
    assert_eq!(said("every 2 weeks"), "2026-12-19 every 2 week[]");
    assert_eq!(said("every other month"), "2026-12-19 every 2 month[]");
    assert_eq!(said("every mon, wed at 17:30"), "2026-12-21 17:30 every 1 week[Mon, Wed]");
    assert_eq!(said("jeden Montag"), "2026-12-21 every 1 week[Mon]");
    assert_eq!(said("every 15th"), "2027-01-15 every 1 month[]");
    assert_eq!(said("every 5 oct"), "2027-10-05 every 1 year[]");
    assert!(when("every! 3 days", day_of("2026-12-19")).unwrap().repeat.unwrap().from_completion);
    assert!(!when("every 3 days", day_of("2026-12-19")).unwrap().repeat.unwrap().from_completion);
}

#[test]
fn half_a_date_is_no_date() {
    for text in ["every full moon", "every last friday", "someday", "every day starting 5 jan", "32.13.2026", "every 0 days", "every", "at 9:00", "", "feb 30", "every mon blah"] {
        assert_eq!(said(text), "none", "{text}");
    }
}

#[test]
fn a_backup_gives_a_list_per_project_and_section() {
    let bed = Bed::new("todoist");
    let csv = "\u{feff}TYPE,CONTENT,DESCRIPTION,PRIORITY,INDENT,AUTHOR,RESPONSIBLE,DATE,DATE_LANG,TIMEZONE\n\
        task,Pay rent @home @bank_stuff,by transfer,1,1,Me (1),,every month,en,Europe/Berlin\n\
        note,\"see [[file {\"\"file_name\"\":\"\"a.pdf\"\",\"\"file_url\"\":\"\"https://f.example/a.pdf\"\"}]]\",,,,Me (1),,,,\n\
        task,Check amount,,4,2,Me (1),,,en,\n\
        task,Ask Anna,,4,2,Me (1),,every full moon,en,\n\
        ,,,,,,,,,\n\
        section,Later,,,,,,,,\n\
        task,mail me@example.org,,3,1,Me (1),Anna (2),,en,\n";
    let zip = bed.zip("backup.zip", &[("Home [2203306141].csv", csv.as_bytes()), ("notes.csv", b"a,b\n1,2\n")]);
    let (_, found) = bed.read(&[zip], &[Kind::Tasks, Kind::Files]);
    let rows: Vec<(&str, &str, &str)> = found.tasks.iter().map(|t| (t.group.as_str(), t.list_name.as_str(), t.task.title.as_str())).collect();
    assert_eq!(rows, vec![("Home", "Home", "Pay rent"), ("Home", "Home", "Ask Anna"), ("Home", "Later", "mail me@example.org")]);
    let rent = &found.tasks[0].task;
    assert_eq!((rent.priority, rent.tags.clone()), (Priority::High, vec!["home".to_string(), "bank stuff".to_string()]));
    assert_eq!(rent.notes, "by transfer\nsee a.pdf https://f.example/a.pdf");
    assert_eq!(rent.repeat.as_ref().map(|r| r.unit), Some(Unit::Month));
    assert_eq!(rent.subtasks.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), vec!["Check amount"]);
    assert_eq!(found.tasks[1].task.notes, "every full moon\n\u{2191} Pay rent");
    assert_eq!(found.tasks[2].task.notes, "responsible: Anna (2)");
    let left: Vec<(&str, &Why)> = found.left.iter().map(|l| (l.what.as_str(), &l.why)).collect();
    assert_eq!(left, vec![("Todoist: Home", &Why::NotInExport), ("Todoist: Home", &Why::DateAsText), ("Todoist", &Why::ServiceLeavesOut("azimport-why-todoist-completed"))]);
    assert_eq!(found.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["notes.csv"]);
}

#[test]
fn a_project_is_told_by_the_id_in_its_file_name() {
    assert_eq!(project_of("Work [2203306141].csv"), Some(("Work".into(), "2203306141".into())));
    assert_eq!(project_of("Work.csv"), None);
    assert_eq!(project_of("Prices [draft].csv"), None);
}
