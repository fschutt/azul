use azul_pim::rrule::{Freq, RepeatEnd, Rule};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use chrono_tz::Tz;

use super::{copy, create, edit, leave_out, parse_duration, view, EditError, Editor, Left, Shown, Which};
use crate::doc::{Doc, DocError};

const BERLIN: Tz = Tz::Europe__Berlin;

fn d(m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, m, day).unwrap()
}

fn t(h: u32, m: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, 0).unwrap()
}

fn now() -> NaiveDateTime {
    d(12, 21).and_time(t(22, 0))
}

fn me() -> Vec<String> {
    vec![String::from("ann@example.org")]
}

fn editor(me: &[String]) -> Editor<'_> {
    Editor { zone: BERLIN, now: now(), me }
}

/// A calendar with the zones an entry needs, and `events`.
fn calendar(events: &str) -> String {
    let zone = super::vtimezone(Tz::America__New_York, 2025).to_text();
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Other//EN\r\n{zone}{events}END:VCALENDAR\r\n")
}

fn event(lines: &str) -> String {
    calendar(&format!("BEGIN:VEVENT\r\nUID:e1\r\nX-NOBODY-KNOWS;A=1:kept\r\n{lines}\r\nEND:VEVENT\r\n"))
}

fn views(raw: &str) -> Vec<Shown> {
    let mut all = view(raw, BERLIN, d(12, 31)).unwrap();
    all.sort_by_key(|s| (s.which.clone(), s.day));
    all
}

fn whole(raw: &str) -> Shown {
    views(raw).into_iter().find(|s| s.which == Which::Whole).unwrap()
}

fn change(raw: &str, f: impl Fn(&mut Shown)) -> String {
    let before = whole(raw);
    let mut after = before.clone();
    f(&mut after);
    edit(raw, &before, &after, &editor(&me())).unwrap()
}

/// Every day (and hour) the entry is on, from March to December, as the calendar would show it.
fn all_dates(raw: &str) -> Vec<(NaiveDate, NaiveTime)> {
    let mut out = Vec::new();
    for s in views(raw) {
        match &s.repeat {
            Some(rule) => out.extend(rule.dates(s.day, &s.except, d(1, 1), d(12, 31)).into_iter().map(|day| (day, s.start))),
            None => out.push((s.day, s.start)),
        }
    }
    out.sort();
    out
}

const TIMED: &str = "DTSTART;TZID=Europe/Berlin:20260615T090030\r\nDTEND;TZID=Europe/Berlin:20260615T100045\r\nSUMMARY:Tea\\, green\r\n\
    DESCRIPTION:one\\ntwo\r\nX-ALT-DESC;FMTTYPE=text/html:<b>one</b>\r\nLOCATION:Hall";

#[test]
fn an_event_is_shown_in_the_readers_zone() {
    let s = whole(&event(TIMED));
    assert_eq!((s.title.as_str(), s.notes.as_str(), s.location.as_str()), ("Tea, green", "one\ntwo", "Hall"));
    assert_eq!((s.day, s.start, s.end, s.all_day, s.cut), (d(6, 15), t(9, 0), t(10, 0), false, false));
    let ny = whole(&event("DTSTART;TZID=America/New_York:20260615T200000\r\nDURATION:PT1H30M\r\nSUMMARY:Call"));
    assert_eq!((ny.day, ny.start, ny.end), (d(6, 16), t(2, 0), t(3, 30)));
    let utc = whole(&event("DTSTART:20261215T080000Z\r\nDTEND:20261215T083000Z"));
    assert_eq!((utc.start, utc.title.as_str()), (t(9, 0), ""));
    let days = whole(&event("DTSTART;VALUE=DATE:20260810\r\nDTEND;VALUE=DATE:20260815"));
    assert_eq!((days.all_day, days.day, days.last_day), (true, d(8, 10), d(8, 14)));
}

#[test]
fn a_new_title_leaves_every_other_line_as_it_is() {
    let raw = event(TIMED);
    let text = change(&raw, |s| s.title = "Coffee".into());
    let kept = |t: &str| -> Vec<String> {
        t.split_inclusive("\r\n").filter(|l| !l.starts_with("SUMMARY") && !l.starts_with("DTSTAMP") && !l.starts_with("LAST-MOD")).map(str::to_string).collect()
    };
    assert_eq!(kept(&text), kept(&raw));
    assert!(text.contains("SUMMARY:Coffee\r\n") && text.contains("LAST-MODIFIED:20261221T220000Z"), "{text}");
    let text = change(&raw, |s| s.notes = "three".into());
    assert!(!text.contains("X-ALT-DESC") && text.contains("DESCRIPTION:three"), "the old words as HTML go: {text}");
}

#[test]
fn a_moved_event_stays_in_its_own_zone() {
    let raw = event("DTSTART;TZID=America/New_York:20260615T200000\r\nDURATION:PT1H30M\r\nSUMMARY:Call\r\nSEQUENCE:4");
    let text = change(&raw, |s| {
        s.start = t(4, 0);
        s.end = t(5, 30);
    });
    assert!(text.contains("DTSTART;TZID=America/New_York:20260615T220000\r\n"), "{text}");
    assert!(text.contains("DURATION:PT1H30M\r\n") && !text.contains("DTEND") && text.contains("SEQUENCE:5\r\n"), "{text}");
    let longer = change(&raw, |s| s.end = t(4, 0));
    assert!(longer.contains("DTSTART;TZID=America/New_York:20260615T200000\r\n"), "{longer}");
    assert!(longer.contains("DTEND;TZID=America/New_York:20260615T220000\r\n") && !longer.contains("DURATION"), "{longer}");
}

#[test]
fn an_event_past_midnight_keeps_its_real_end() {
    let raw = event("DTSTART;TZID=Europe/Berlin:20260615T220000\r\nDTEND;TZID=Europe/Berlin:20260616T020000\r\nSUMMARY:Party");
    let s = whole(&raw);
    assert_eq!((s.end, s.cut), (t(23, 59), true));
    let text = change(&raw, |s| s.start = t(21, 0));
    assert!(text.contains("20260615T210000") && text.contains("DTEND;TZID=Europe/Berlin:20260616T010000"), "{text}");
    let trip = event("DTSTART;TZID=Europe/Berlin:20260612T180000\r\nDTEND;TZID=Europe/Berlin:20260614T200000\r\nSUMMARY:Trip");
    let s = whole(&trip);
    assert_eq!((s.all_day, s.day, s.last_day, s.cut), (true, d(6, 12), d(6, 14), true));
    let text = change(&trip, |s| {
        s.day = d(6, 13);
        s.last_day = d(6, 15);
    });
    assert!(text.contains("20260613T180000") && text.contains("20260615T200000"), "{text}");
}

#[test]
fn whole_days_become_hours_and_back() {
    let raw = event("DTSTART;VALUE=DATE:20260810\r\nDTEND;VALUE=DATE:20260811\r\nSUMMARY:Day");
    let timed = change(&raw, |s| {
        s.all_day = false;
        s.start = t(9, 0);
        s.end = t(10, 0);
    });
    assert!(timed.contains("DTSTART;TZID=Europe/Berlin:20260810T090000\r\nDTEND;TZID=Europe/Berlin:20260810T100000"), "{timed}");
    assert!(timed.contains("TZID:Europe/Berlin\r\n"), "the zone's rules come with it: {timed}");
    let back = change(&timed, |s| {
        s.all_day = true;
        s.last_day = d(8, 11);
    });
    assert!(back.contains("DTSTART;VALUE=DATE:20260810\r\nDTEND;VALUE=DATE:20260812"), "{back}");
}

const WEEKLY: &str = "DTSTART;TZID=Europe/Berlin:20260601T090000\r\nDTEND;TZID=Europe/Berlin:20260601T100000\r\nSUMMARY:Stand-up\r\n\
    RRULE:FREQ=WEEKLY;UNTIL=20260706T070000Z\r\nEXDATE;TZID=Europe/Berlin:20260615T090000";

/// The series of [`WEEKLY`] with the date of 22 June at 11:00.
fn series() -> String {
    calendar(&format!(
        "BEGIN:VEVENT\r\nUID:e1\r\n{WEEKLY}\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:e1\r\nRECURRENCE-ID;TZID=Europe/Berlin:20260622T090000\r\n\
         DTSTART;TZID=Europe/Berlin:20260622T110000\r\nDTEND;TZID=Europe/Berlin:20260622T120000\r\nSUMMARY:Stand-up\\, late\r\nEND:VEVENT\r\n"
    ))
}

#[test]
fn a_series_is_shown_with_its_changed_and_without_its_left_out_dates() {
    let nine = t(9, 0);
    assert_eq!(all_dates(&series()), vec![(d(6, 1), nine), (d(6, 8), nine), (d(6, 22), t(11, 0)), (d(6, 29), nine), (d(7, 6), nine)]);
}

#[test]
fn a_moved_series_takes_its_left_out_and_changed_dates_along() {
    let text = change(&series(), |s| {
        s.start = t(8, 0);
        s.end = t(9, 0);
    });
    let eight = t(8, 0);
    assert_eq!(all_dates(&text), vec![(d(6, 1), eight), (d(6, 8), eight), (d(6, 22), t(11, 0)), (d(6, 29), eight), (d(7, 6), eight)], "{text}");
    // later in the day: the last date still counts
    let text = change(&series(), |s| {
        s.start = t(15, 0);
        s.end = t(16, 0);
    });
    assert_eq!(all_dates(&text).last(), Some(&(d(7, 6), t(15, 0))), "{text}");
    // to Tuesday: the rule names no weekday, so the whole series goes, and what was left out stays out
    let text = change(&series(), |s| s.day = d(6, 2));
    let days: Vec<NaiveDate> = all_dates(&text).into_iter().map(|(day, _)| day).collect();
    assert_eq!(days, vec![d(6, 2), d(6, 9), d(6, 22), d(6, 30)], "{text}");
}

#[test]
fn a_date_left_out_here_is_left_out_there() {
    let raw = series();
    let text = change(&raw, |s| {
        s.except.push(d(6, 29));
        s.except.sort();
    });
    assert!(text.contains("EXDATE;TZID=Europe/Berlin:20260629T090000\r\n"), "{text}");
    assert_eq!(all_dates(&text).len(), 4);
    // and in again (Undo)
    let back = change(&text, |s| s.except.retain(|day| *day != d(6, 29)));
    assert_eq!(all_dates(&back), all_dates(&raw), "{back}");
    // the changed date, left out by its own handle
    let Left::Text(text) = leave_out(&raw, &Which::Date("20260622T090000".into()), &editor(&me())).unwrap() else { panic!() };
    assert_eq!(all_dates(&text).len(), 4, "{text}");
    assert!(!text.contains("RECURRENCE-ID") && text.contains("20260622T090000"), "{text}");
    assert_eq!(leave_out(&raw, &Which::Whole, &editor(&me())), Ok(Left::Nothing));
}

/// 09:00 in New York is 15:00 in Berlin, but 14:00 from 8 to 28 March, when only New York has summer time.
#[test]
fn a_series_of_another_zone_is_at_its_true_hour_on_every_date() {
    let raw = event("DTSTART;TZID=America/New_York:20260203T090000\r\nDTEND;TZID=America/New_York:20260203T100000\r\nSUMMARY:Call\r\nRRULE:FREQ=WEEKLY;COUNT=10");
    let dates = all_dates(&raw);
    assert_eq!(dates.len(), 10, "{dates:?}");
    for (day, time) in &dates {
        let summer_there_only = *day >= d(3, 8) && *day < d(3, 29);
        assert_eq!(*time, if summer_there_only { t(14, 0) } else { t(15, 0) }, "{day}");
    }
    // one of the odd ones moved: it is a changed date of the series, not a second event
    let odd = views(&raw).into_iter().find(|s| s.day == d(3, 10)).unwrap();
    assert!(matches!(odd.which, Which::Date(_)));
    let after = Shown { start: t(16, 0), end: t(17, 0), ..odd.clone() };
    let text = edit(&raw, &odd, &after, &editor(&me())).unwrap();
    assert!(text.contains("RECURRENCE-ID;TZID=America/New_York:20260310T090000\r\n"), "{text}");
    assert!(text.contains("DTSTART;TZID=America/New_York:20260310T110000\r\n"), "{text}");
    let dates = all_dates(&text);
    assert_eq!((dates.len(), dates.contains(&(d(3, 10), t(16, 0)))), (10, true), "{dates:?}");
}

#[test]
fn a_series_whose_days_are_other_days_here_is_shown_date_by_date() {
    // Mondays 20:00 in New York are Tuesdays 02:00 in Berlin
    let raw = event("DTSTART;TZID=America/New_York:20260601T200000\r\nDURATION:PT1H\r\nSUMMARY:Call\r\nRRULE:FREQ=WEEKLY;BYDAY=MO;COUNT=3\r\nEXDATE;TZID=America/New_York:20260608T200000");
    assert_eq!(all_dates(&raw), vec![(d(6, 2), t(2, 0)), (d(6, 16), t(2, 0))]);
    let one = views(&raw).remove(0);
    let Left::Text(text) = leave_out(&raw, &one.which, &editor(&me())).unwrap() else { panic!() };
    assert_eq!(all_dates(&text), vec![(d(6, 16), t(2, 0))]);
}

#[test]
fn the_last_working_day_of_the_month_is_shown_though_the_app_has_no_word_for_it() {
    let raw = event("DTSTART;TZID=Europe/Berlin:20260130T090000\r\nDURATION:PT1H\r\nSUMMARY:Pay\r\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=6");
    let days: Vec<NaiveDate> = all_dates(&raw).into_iter().map(|(day, _)| day).collect();
    assert_eq!(days, vec![d(1, 30), d(2, 27), d(3, 31), d(4, 30), d(5, 29), d(6, 30)]);
    // a rule nobody here follows: its first date, and the text is not touched by it
    let odd = event("DTSTART:20260105T090000Z\r\nDURATION:PT1H\r\nSUMMARY:X\r\nRRULE:FREQ=YEARLY;BYWEEKNO=20");
    assert_eq!(all_dates(&odd).len(), 1);
}

#[test]
fn extra_dates_and_a_day_left_out_as_a_day() {
    let raw = event("DTSTART;TZID=Europe/Berlin:20260601T090000\r\nDURATION:PT1H\r\nSUMMARY:X\r\nRRULE:FREQ=DAILY;COUNT=4\r\nRDATE;TZID=Europe/Berlin:20260610T140000\r\nEXDATE;VALUE=DATE:20260602");
    let nine = t(9, 0);
    assert_eq!(all_dates(&raw), vec![(d(6, 1), nine), (d(6, 3), nine), (d(6, 4), nine), (d(6, 10), t(14, 0))]);
}

#[test]
fn a_series_ended_by_the_app_ends_with_its_changed_dates() {
    let text = change(&series(), |s| s.repeat = None);
    assert_eq!(all_dates(&text), vec![(d(6, 1), t(9, 0))]);
    let own = &text[text.find("BEGIN:VEVENT").unwrap()..]; // the zone has rules of its own
    assert!(!own.contains("RRULE") && !own.contains("EXDATE") && !own.contains("RECURRENCE-ID"), "{text}");
    let until = change(&event(TIMED), |s| s.repeat = Some(Rule::new(Freq::Daily).with_end(RepeatEnd::Until(d(6, 18)))));
    assert!(until.contains("RRULE:FREQ=DAILY;UNTIL=20260618T070030Z\r\n"), "{until}");
    assert_eq!(all_dates(&until).len(), 4);
}

#[test]
fn a_new_event_brings_its_zone_and_reads_back_as_it_was() {
    let shown = Shown {
        which: Which::Whole,
        title: "Tea; green".into(),
        location: "Hall".into(),
        notes: "a\nb".into(),
        all_day: false,
        day: d(3, 23),
        last_day: d(3, 23),
        start: t(9, 0),
        end: t(9, 45),
        repeat: Some(Rule::new(Freq::Weekly).with_end(RepeatEnd::Count(4))),
        except: vec![d(3, 30)],
        attendees: vec!["ben@example.org".into()],
        reminder: Some(15),
        meeting: None,
        cut: false,
    };
    let me = me();
    let text = create(&shown, "new-1", &editor(&me));
    assert_eq!(views(&text), vec![shown.clone()], "{text}");
    assert!(text.lines().all(|l| l.len() <= 75), "{text}");
    let text = text.replace("\r\n ", "");
    assert!(text.contains("BEGIN:VTIMEZONE\r\nTZID:Europe/Berlin"), "{text}");
    assert!(text.contains("ORGANIZER:mailto:ann@example.org") && text.contains("SCHEDULE-AGENT=CLIENT:mailto:ben@example.org"), "{text}");
    assert_eq!(text.matches("BEGIN:VTIMEZONE").count(), 1);
    Doc::parse(&text).unwrap();
    let day = create(&Shown { all_day: true, start: NaiveTime::MIN, end: t(23, 59), repeat: None, except: vec![], ..shown }, "n", &editor(&me));
    assert!(day.contains("DTSTART;VALUE=DATE:20260323\r\nDTEND;VALUE=DATE:20260324") && !day.contains("VTIMEZONE"), "{day}");
}

#[test]
fn an_invitation_of_somebody_else_only_takes_a_reminder() {
    let raw = event(&format!("{TIMED}\r\nORGANIZER;CN=Ben:mailto:ben@example.org\r\nATTENDEE;PARTSTAT=ACCEPTED:MAILTO:Ann@example.org\r\nATTENDEE:mailto:cem@example.org"));
    let before = whole(&raw);
    let renamed = Shown { title: "Mine".into(), ..before.clone() };
    let me = me();
    assert_eq!(edit(&raw, &before, &renamed, &editor(&me)), Err(EditError::NotTheOrganizer));
    let remind = Shown { reminder: Some(30), ..before.clone() };
    let text = edit(&raw, &before, &remind, &editor(&me)).unwrap();
    assert!(text.contains("TRIGGER:-PT30M") && text.contains("PARTSTAT=ACCEPTED:MAILTO:Ann@example.org"), "{text}");
    // the calendar of somebody who shared it: the event is theirs and nobody invited me
    let theirs = raw.replace("Ann@example.org", "dora@example.org");
    let (before, me) = (whole(&theirs), self::me());
    assert!(edit(&theirs, &before, &Shown { title: "New".into(), ..before.clone() }, &editor(&me)).is_ok());
}

#[test]
fn a_reminder_changes_its_own_alarm_only() {
    let alarms = "BEGIN:VALARM\r\nACTION:EMAIL\r\nTRIGGER:-P1D\r\nEND:VALARM\r\nBEGIN:VALARM\r\nUID:a\r\nACTION:DISPLAY\r\nTRIGGER:-PT15M\r\nACKNOWLEDGED:20260101T000000Z\r\nEND:VALARM";
    let raw = event(&format!("{TIMED}\r\n{alarms}"));
    assert_eq!(whole(&raw).reminder, Some(15));
    let text = change(&raw, |s| s.reminder = Some(60));
    assert!(text.contains("TRIGGER:-PT1H") && text.contains("TRIGGER:-P1D") && !text.contains("ACKNOWLEDGED"), "{text}");
    let none = change(&raw, |s| s.reminder = None);
    assert!(none.contains("ACTION:EMAIL") && !none.contains("DISPLAY"), "{none}");
    assert_eq!(whole(&none).reminder, None);
}

#[test]
fn people_added_and_taken_off() {
    let raw = event(&format!("{TIMED}\r\nATTENDEE;CN=Ben;PARTSTAT=ACCEPTED:mailto:ben@example.org\r\nATTENDEE:mailto:cem@example.org"));
    let text = change(&raw, |s| s.attendees = vec!["ben@example.org".into(), "dora@example.org".into()]);
    assert!(text.contains("ATTENDEE;CN=Ben;PARTSTAT=ACCEPTED:mailto:ben@example.org\r\n"), "{text}");
    assert!(!text.contains("cem@") && text.contains("mailto:dora@example.org"), "{text}");
}

#[test]
fn a_date_that_is_none_of_the_series_is_not_invented() {
    let raw = series();
    let mut s = views(&raw).into_iter().find(|s| s.which != Which::Whole).unwrap();
    for id in ["20260623T090000", "20260615T090000Z", "nonsense", ""] {
        s.which = Which::Date(id.into());
        assert_eq!(edit(&raw, &s, &Shown { title: "x".into(), ..s.clone() }, &editor(&me())), Err(EditError::NoSuchDate), "{id}");
        assert_eq!(leave_out(&raw, &s.which, &editor(&me())), Err(EditError::NoSuchDate), "{id}");
    }
}

#[test]
fn a_cancelled_event_and_a_text_without_one() {
    assert!(views(&event("DTSTART:20260105T090000Z\r\nSTATUS:CANCELLED")).is_empty());
    let none = view("BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n", BERLIN, d(12, 31));
    assert_eq!(none, Err(DocError::Missing));
    assert_eq!(view(&event("SUMMARY:no start"), BERLIN, d(12, 31)), Err(DocError::Missing));
}

#[test]
fn a_hostile_rule_ends() {
    for rule in ["FREQ=DAILY;INTERVAL=4294967295", "FREQ=YEARLY;INTERVAL=999999;BYDAY=MO;BYSETPOS=1", "FREQ=MONTHLY;BYDAY=MO;BYSETPOS=5;COUNT=4294967295", "FREQ=WEEKLY;BYDAY=MO;BYSETPOS=300"] {
        let raw = event(&format!("DTSTART:19000101T090000Z\r\nDURATION:P9999D\r\nRRULE:{rule}"));
        let all = view(&raw, BERLIN, d(12, 31)).unwrap();
        assert!(all.len() <= crate::limits::OCCURRENCES_MAX + 1, "{rule}");
    }
    assert_eq!(parse_duration("P99999999W"), None);
    assert_eq!(parse_duration("-PT15M"), Some(-900));
    assert_eq!(parse_duration("PT5"), None);
    assert!(view(&event("DTSTART:99991231T235959Z\r\nDTEND:99991231T235959Z"), BERLIN, d(12, 31)).is_err());
}

#[test]
fn the_copy_kept_beside_the_servers_event_writes_to_nobody() {
    let raw = event(&format!("{TIMED}\r\nORGANIZER:mailto:ann@example.org\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:ben@example.org"));
    let text = copy(&raw, "e2", |t| format!("{t} (2)")).unwrap();
    assert!(text.contains("UID:e2") && !text.contains("UID:e1") && text.contains("SUMMARY:Tea\\, green (2)"), "{text}");
    assert!(text.contains("PARTSTAT=ACCEPTED;SCHEDULE-AGENT=CLIENT:mailto:ben@example.org"), "{text}");
    assert!(text.contains("ORGANIZER;SCHEDULE-AGENT=CLIENT:mailto:ann@example.org"), "{text}");
}
