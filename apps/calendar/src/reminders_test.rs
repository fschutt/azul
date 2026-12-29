//! Reminders with a fixed clock, in Berlin's summer and winter time.

use azul_storage::{Drive, LocalDrive};
use chrono::{FixedOffset, MappedLocalTime, NaiveTime, Offset};

use super::*;
use crate::{event, rrule::Rule, test_dir::TempDir};

/// Berlin in 2026: summer time (UTC+2) from 29 March 01:00 to 25 October 01:00 UTC, else UTC+1.
#[derive(Debug, Clone, Copy)]
struct Berlin;

impl Berlin {
    fn hours(utc: NaiveDateTime) -> i32 {
        let at = |m, d| day(2026, m, d).and_hms_opt(1, 0, 0).unwrap();
        if utc >= at(3, 29) && utc < at(10, 25) {
            2
        } else {
            1
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct BerlinOffset(FixedOffset);

impl Offset for BerlinOffset {
    fn fix(&self) -> FixedOffset {
        self.0
    }
}

impl TimeZone for Berlin {
    type Offset = BerlinOffset;

    fn from_offset(_: &BerlinOffset) -> Self {
        Berlin
    }
    fn offset_from_local_date(&self, local: &NaiveDate) -> MappedLocalTime<BerlinOffset> {
        self.offset_from_local_datetime(&local.and_time(NaiveTime::MIN))
    }
    fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> MappedLocalTime<BerlinOffset> {
        let offset = |h: i32| BerlinOffset(FixedOffset::east_opt(h * 3600).unwrap());
        let fits = |h: i32| Berlin::hours(*local - Duration::hours(i64::from(h))) == h;
        match (fits(2), fits(1)) {
            (true, true) => MappedLocalTime::Ambiguous(offset(2), offset(1)),
            (true, false) => MappedLocalTime::Single(offset(2)),
            (false, true) => MappedLocalTime::Single(offset(1)),
            (false, false) => MappedLocalTime::None,
        }
    }
    fn offset_from_utc_date(&self, utc: &NaiveDate) -> BerlinOffset {
        self.offset_from_utc_datetime(&utc.and_time(NaiveTime::MIN))
    }
    fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> BerlinOffset {
        BerlinOffset(FixedOffset::east_opt(Berlin::hours(*utc) * 3600).unwrap())
    }
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

/// The instant of a wall-clock time in Berlin.
fn at(m: u32, d: u32, h: u32, min: u32) -> i64 {
    instant(&Berlin, day(2026, m, d).and_hms_opt(h, min, 0).unwrap()).unwrap()
}

fn event(n: u32, title: &str, date: NaiveDate, hour: u32, reminder: Option<u32>) -> Event {
    let time = |h| NaiveTime::from_hms_opt(h, 0, 0).unwrap();
    let id = format!("00000000-0000-4000-8000-{n:012}");
    let mut e = Event::create(&id, title, date, time(hour), time(hour + 1), None).unwrap();
    e.reminder = reminder;
    e
}

fn all_day(n: u32, title: &str, date: NaiveDate, reminder: Option<u32>) -> Event {
    let mut e = event(n, title, date, 0, reminder);
    e.all_day = true;
    e.check().unwrap()
}

fn planned(events: &[Event], now: i64) -> Vec<Planned> {
    plan(events, now, &Berlin, |_| true)
}

fn times(plan: &[Planned]) -> Vec<i64> {
    plan.iter().map(|p| p.at_ms).collect()
}

fn due_titles(events: &[Event], now: i64, memory: &Memory) -> Vec<(String, bool)> {
    due(events, now, &Berlin, memory, |_| true)
        .into_iter()
        .map(|d| {
            let title = events.iter().find(|e| e.id == d.ring.event).unwrap().title.clone();
            (title, d.late)
        })
        .collect()
}

#[test]
fn the_coming_reminders_are_planned_soonest_first() {
    let _words = crate::l10n::in_english();
    let mut room = event(1, "Review", day(2026, 9, 30), 9, Some(15));
    room.location = String::from("Room 4");
    let events = [
        room,
        event(2, "Trip", day(2026, 10, 1), 8, Some(1440)),
        event(3, "Quiet", day(2026, 9, 30), 9, None),
        event(4, "Far", day(2026, 10, 20), 9, Some(15)),
        event(5, "Noon", day(2026, 9, 30), 12, Some(0)),
    ];
    let plan = planned(&events, at(9, 30, 7, 0));
    assert_eq!(times(&plan), [at(9, 30, 8, 0), at(9, 30, 8, 45), at(9, 30, 12, 0)]);
    assert_eq!(plan[0].title, "Trip");
    assert_eq!(plan[0].body, "Thursday 1 October, 08:00 - 09:00", "it is read the day before");
    assert_eq!(plan[1].body, "09:00 - 10:00, Room 4");
    assert_eq!(
        parse_id(&plan[1].id),
        Some((events[0].id.clone(), day(2026, 9, 30))),
        "a click finds the event"
    );
    assert_eq!(parse_id("alarm:x:1"), None);
    assert_eq!(parse_id("azcal..2026-09-30"), None);
}

#[test]
fn an_all_day_event_reminds_at_nine_on_the_day_before() {
    let _words = crate::l10n::in_english();
    let events = [
        all_day(1, "Birthday", day(2026, 10, 3), Some(ALL_DAY_DEFAULT)),
        // What the editor wrote before: 23:45 was nobody's wish.
        all_day(2, "Old", day(2026, 10, 4), Some(15)),
        all_day(3, "Chosen", day(2026, 10, 5), Some(0)),
    ];
    let plan = planned(&events, at(9, 30, 7, 0));
    assert_eq!(times(&plan), [at(10, 2, 9, 0), at(10, 3, 9, 0), at(10, 5, 0, 0)]);
    assert_eq!(plan[0].body, "Saturday 3 October");
    // The clocks change in the night of 25 October: 9:00 stays 9:00.
    let events = [all_day(1, "After the change", day(2026, 10, 25), Some(ALL_DAY_DEFAULT))];
    assert_eq!(times(&planned(&events, at(10, 20, 0, 0))), [at(10, 24, 9, 0)]);
}

#[test]
fn a_repeat_rings_on_its_wall_clock_over_a_change_of_the_clocks() {
    let _words = crate::l10n::in_english();
    let mut standup = event(1, "Standup", day(2026, 10, 23), 9, Some(15));
    standup.repeat = Some(Rule::parse("FREQ=DAILY").unwrap());
    standup.except = vec![day(2026, 10, 26)];
    let plan = planned(&[standup], at(10, 23, 12, 0));
    assert_eq!(plan.len(), 13, "fourteen days, one of them skipped");
    assert_eq!(times(&plan)[..3], [at(10, 24, 8, 45), at(10, 25, 8, 45), at(10, 27, 8, 45)]);
    assert_eq!(
        plan[1].at_ms - plan[0].at_ms,
        25 * 3_600_000,
        "the night of the change is an hour longer"
    );
    // A time the clocks skip (29 March, 02:00 - 03:00) is read an hour later.
    let night = event(2, "Night", day(2026, 3, 29), 2, Some(0));
    assert_eq!(times(&planned(&[night], at(3, 28, 12, 0))), [at(3, 29, 3, 0)]);
    // A day before keeps the time of day, two hours before a start are two hours.
    let trip = event(3, "Trip", day(2026, 10, 25), 9, Some(1440));
    assert_eq!(times(&planned(&[trip], at(10, 20, 0, 0))), [at(10, 24, 9, 0)]);
}

#[test]
fn sixty_four_are_planned_at_most_the_soonest() {
    let events: Vec<Event> = (0..100)
        .map(|n| event(n, "x", day(2026, 10, 1) + Duration::days(i64::from(n % 10)), 8 + n / 10, Some(5)))
        .collect();
    let plan = planned(&events, at(9, 30, 7, 0));
    assert_eq!(plan.len(), BUDGET);
    assert!(plan.windows(2).all(|w| w[0].at_ms <= w[1].at_ms));
    assert!(plan[63].at_ms < at(10, 8, 0, 0), "the later ones wait for a later plan");
}

fn held(plan: &[Planned]) -> Vec<Held> {
    plan.iter()
        .map(|p| Held {
            id: p.id.clone(),
            at_ms: p.at_ms,
        })
        .collect()
}

#[test]
fn an_edit_replaces_a_delete_withdraws_and_what_rang_stays() {
    let now = at(9, 30, 7, 0);
    let mut events = vec![
        event(1, "Moved", day(2026, 10, 1), 9, Some(15)),
        event(2, "Deleted", day(2026, 10, 1), 10, Some(15)),
        event(3, "Same", day(2026, 10, 1), 11, Some(15)),
        event(4, "Next day", day(2026, 10, 1), 12, Some(15)),
        event(5, "Rang", day(2026, 9, 30), 8, Some(15)),
    ];
    let before = planned(&events, now);
    assert_eq!(changes(None, &[], &before, now), (before.clone(), vec![]), "a start posts all");
    assert_eq!(changes(Some(&before), &held(&before), &before, now), (vec![], vec![]));

    let time = |h| NaiveTime::from_hms_opt(h, 0, 0).unwrap();
    events[0].start = time(14);
    events[0].end = time(15);
    events[3].date = day(2026, 10, 2);
    events[3].last_day = day(2026, 10, 2);
    events.remove(1);
    let later = at(9, 30, 7, 50);
    let after = planned(&events, later);
    let (post, withdraw) = changes(Some(&before), &held(&before), &after, later);
    assert_eq!(post.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Moved", "Next day"]);
    assert_eq!(post[0].id, before[1].id, "another time of that day replaces the old one");
    let ids = |n: usize| before[n].id.clone();
    assert_eq!(withdraw, [ids(2), ids(4)], "the deleted one and the old day; what rang stays");

    // A new start knows only the file: it posts everything and withdraws what went meanwhile.
    let (post, withdraw) = changes(None, &held(&before), &after, later);
    assert_eq!(post, after);
    assert_eq!(withdraw.len(), 2);
}

#[test]
fn a_reminder_is_due_from_its_time_until_just_after_the_start_and_once() {
    let events = [
        event(1, "Standup", day(2026, 9, 30), 9, Some(15)),
        event(2, "Review", day(2026, 10, 1), 8, Some(1440)),
        event(3, "Quiet", day(2026, 9, 30), 9, None),
    ];
    let mut memory = Memory::default();
    let on_time = |t: &str| (t.to_string(), false);
    assert!(due_titles(&events, at(9, 30, 7, 59), &memory).is_empty());
    assert_eq!(due_titles(&events, at(9, 30, 8, 0), &memory), [on_time("Review")]);
    assert_eq!(
        due_titles(&events, at(9, 30, 9, 5), &memory),
        [on_time("Review"), on_time("Standup")],
        "every one that is due"
    );
    assert_eq!(due_titles(&events, at(9, 30, 9, 6), &memory), [on_time("Review")]);
    for d in due(&events, at(9, 30, 9, 0), &Berlin, &memory, |_| true) {
        memory.rang(&d.ring, at(9, 30, 9, 0));
    }
    assert!(due_titles(&events, at(9, 30, 9, 1), &memory).is_empty(), "once");
    let hidden = due(&events, at(9, 30, 9, 1), &Berlin, &Memory::default(), |e| e.title != "Review");
    assert_eq!(hidden.len(), 1);
}

#[test]
fn a_reminder_slept_through_rings_once_after_waking() {
    let mut events = vec![
        event(1, "Morning", day(2026, 9, 30), 9, Some(15)),
        event(2, "Two days ago", day(2026, 9, 28), 9, Some(15)),
        all_day(3, "Holiday", day(2026, 10, 1), Some(ALL_DAY_DEFAULT)),
    ];
    let mut memory = Memory {
        seen_ms: at(9, 27, 22, 0),
        ..Memory::default()
    };
    let woke = at(9, 30, 18, 0);
    assert_eq!(
        due_titles(&events, woke, &memory),
        [(String::from("Morning"), true), (String::from("Holiday"), false)],
        "over for a day: no more"
    );
    for d in due(&events, woke, &Berlin, &memory, |_| true) {
        memory.rang(&d.ring, woke);
    }
    assert!(due_titles(&events, woke, &memory).is_empty(), "a crash before the next look");
    memory.seen_ms = woke;
    assert!(due_titles(&events, woke + 20_000, &memory).is_empty());
    // An event that is imported when it is over was never missed.
    events.push(event(4, "Imported", day(2026, 9, 30), 8, Some(15)));
    assert!(due_titles(&events, woke + 20_000, &memory).is_empty());
    // Moved to the evening, it rings again.
    let time = |h| NaiveTime::from_hms_opt(h, 0, 0).unwrap();
    events[0].start = time(19);
    events[0].end = time(20);
    assert_eq!(due_titles(&events, at(9, 30, 18, 45), &memory), [(String::from("Morning"), false)]);
}

#[test]
fn the_memory_outlives_the_app_and_a_broken_file() {
    let events = [event(1, "Standup", day(2026, 9, 30), 9, Some(15))];
    let now = at(9, 30, 8, 50);
    let mut memory = Memory {
        seen_ms: now,
        held: held(&planned(&events, at(9, 30, 7, 0))),
        ..Memory::default()
    };
    let ring = due(&events, now, &Berlin, &memory, |_| true).remove(0).ring;
    assert!(memory.holds(&ring), "the system was given it: it rang there");
    memory.rang(&ring, now);
    let root = TempDir::create();
    let drive = LocalDrive::new(&root.0);
    drive.put(FILE_NAME, &memory.to_bytes()).unwrap();
    let read = Memory::read(&drive.get(FILE_NAME).unwrap());
    assert_eq!(read, memory);
    assert!(due(&events, now, &Berlin, &read, |_| true).is_empty());
    assert_eq!(Memory::read(b"{\"seen_ms\": 5, \"later\": []}").seen_ms, 5);
    assert_eq!(Memory::read(b"not json"), Memory::default());
    assert_eq!(Memory::read(&vec![b' '; MAX_BYTES + 1]), Memory::default());
    // The file is no event.
    let (events, skipped) = event::load(&drive);
    assert!(events.is_empty() && skipped.is_empty());
    // What cannot ring any more is forgotten when the next one rings.
    let next = Ring {
        event: String::from("another"),
        ..ring.clone()
    };
    memory.rang(&next, now);
    assert_eq!(memory.rung.len(), 2);
    memory.rang(&next, at(10, 9, 0, 0));
    assert_eq!(memory.rung.len(), 1, "the first is over for days");
}

/// The bar of 8:45 stands, the event is put off to the afternoon, then the bar is dismissed.
#[test]
fn a_reminder_that_was_put_off_outlives_the_dismissal_of_the_first() {
    let mut events = vec![event(1, "Sync", day(2026, 9, 30), 9, Some(15))];
    let now = at(9, 30, 8, 50);
    let mut memory = Memory {
        held: held(&planned(&events, at(9, 30, 7, 0))),
        ..Memory::default()
    };
    let id = ring_id(&events[0].id, day(2026, 9, 30));
    assert!(!memory.awaits(&id, now), "it rang: a dismissal may take it away");
    assert!(!memory.awaits_any(now), "nothing left to stay running for");
    let time = |h| NaiveTime::from_hms_opt(h, 0, 0).unwrap();
    events[0].start = time(14);
    events[0].end = time(15);
    memory.held.extend(held(&planned(&events, now)));
    assert!(memory.awaits(&id, now), "13:45 is still to come");
    assert!(memory.awaits_any(now));
}

#[test]
fn a_reminder_counts_as_told_only_where_somebody_rang_it() {
    let (ring, soon, late) = (at(9, 30, 8, 45), at(9, 30, 8, 46), at(9, 30, 9, 30));
    for (keeper, running, now, expected) in [
        // The app itself keeps them: while it runs, also after a sleep.
        (Keeper::Process, true, late, Told::Yes),
        (Keeper::Process, false, soon, Told::No),
        (Keeper::System, false, late, Told::Yes),
        (Keeper::System, true, late, Told::Yes),
        // Windows drops a toast that is minutes late: slept through, or the computer was off.
        (Keeper::SystemForMinutes, true, soon, Told::Yes),
        (Keeper::SystemForMinutes, false, soon, Told::Yes),
        (Keeper::SystemForMinutes, true, late, Told::No),
        (Keeper::SystemForMinutes, false, late, Told::Perhaps),
    ] {
        assert_eq!(told(true, keeper, running, ring, now), expected, "{keeper:?} {running}");
        assert_eq!(told(false, keeper, running, ring, now), Told::No, "never handed over");
    }
}

#[test]
fn a_reminder_of_any_length_is_no_crash() {
    // no file gives an event such a day (`Event::check`): the reminders still do not reckon past the end of the dates
    let on = |mut e: Event, date: NaiveDate| {
        (e.date, e.last_day) = (date, date);
        e
    };
    let events = [
        event(1, "Late", day(2026, 9, 30), 9, Some(u32::MAX)),
        on(event(2, "First day", day(1, 1, 1), 9, Some(1440)), NaiveDate::MIN),
        on(event(3, "Last day", day(9999, 12, 31), 9, Some(1440)), NaiveDate::MAX),
    ];
    assert!(Ring::of(&events[1], NaiveDate::MIN, &Utc).is_none(), "no day before the first");
    let _ = Ring::of(&events[2], NaiveDate::MAX, &Utc);
    let _ = Ring::of(&events[2], NaiveDate::MAX, &FixedOffset::west_opt(12 * 3600).unwrap());
    let _ = planned(&events, at(9, 1, 0, 0));
    let _ = planned(&events, i64::MAX);
    let _ = due(&events, i64::MIN / 2, &Berlin, &Memory::default(), |_| true);
}
