//! Sample data for a first run (`--sample`): a "Work" calendar beside the default one and a
//! week of events around today - repeating ones (every weekday, every other Friday, monthly,
//! weekly), a reminder, a location, an all-day event of three days - so every view has
//! something to show. Written only into a calendar that has no events yet.

use azul_storage::{Drive, DriveError};
use chrono::{Datelike, Duration, NaiveDate, NaiveTime, Weekday};

use crate::{
    calendars::{self, Calendar, Colour},
    event::{self, Event},
    rrule::{ByDay, Freq, Rule},
    sample_de::GERMAN,
    week,
};

fn at(h: u32, m: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, 0).unwrap_or(NaiveTime::MIN)
}

/// The "Work" calendar of the sample, with the id `id`.
#[must_use]
pub fn work_calendar(id: &str) -> Calendar {
    Calendar {
        id: id.to_string(),
        name: String::from("Work"),
        colour: Colour::Green,
    }
}

/// `count` plain events, one after another through the year around `today` (nine to five, a few an
/// hour long, some all day), in the calendar `calendar`: what a busy calendar looks like to the views
/// and to the sync. A test and the scenario ops use it; `count` is cut at [`MANY_EVENTS_MAX`].
#[must_use]
pub fn many_events(
    today: NaiveDate,
    calendar: &str,
    count: usize,
    mut ids: impl FnMut() -> String,
) -> Vec<Event> {
    let first = today - Duration::days(182);
    (0..count.min(MANY_EVENTS_MAX))
        .filter_map(|i| {
            let day = first + Duration::days((i % 365) as i64);
            let hour = 9 + (i % 8) as u32;
            let title = format!("Event {}", i + 1);
            let mut e = Event::create(&ids(), &title, day, at(hour, 0), at(hour, 45), None).ok()?;
            e.calendar = calendar.to_string();
            if i % 17 == 0 {
                e.all_day = true;
                e.start = NaiveTime::MIN;
                e.end = at(23, 59);
                e.last_day = day;
            }
            e.check().ok()
        })
        .collect()
}

/// The most events [`many_events`] makes: the import's own cap.
pub const MANY_EVENTS_MAX: usize = 5_000;

/// The sample events around `today`, their ids drawn from `ids`, the work ones in the calendar
/// `work`.
pub fn sample_events(today: NaiveDate, work: &str, mut ids: impl FnMut() -> String) -> Vec<Event> {
    let monday = week::week_start(today, Weekday::Mon);
    let day = |weekday: Weekday| monday + Duration::days(i64::from(weekday.num_days_from_monday()));
    let mut out = Vec::new();
    let mut add = |mut e: Event, calendar: &str, f: &dyn Fn(&mut Event)| {
        e.calendar = calendar.to_string();
        f(&mut e);
        if let Ok(e) = e.check() {
            out.push(e);
        }
    };
    if let Ok(e) = Event::create(
        &ids(),
        "Team standup",
        day(Weekday::Mon),
        at(9, 30),
        at(9, 45),
        None,
    ) {
        add(e, work, &|e: &mut Event| {
            e.repeat = Some(
                Rule::new(Freq::Weekly).with_by_day(
                    [
                        Weekday::Mon,
                        Weekday::Tue,
                        Weekday::Wed,
                        Weekday::Thu,
                        Weekday::Fri,
                    ]
                    .into_iter()
                    .map(ByDay::every)
                    .collect(),
                ),
            );
        });
    }
    if let Ok(e) = Event::create(
        &ids(),
        "Sprint review",
        day(Weekday::Fri),
        at(14, 0),
        at(15, 0),
        None,
    ) {
        add(e, work, &|e: &mut Event| {
            e.location = String::from("Room 4");
            e.repeat = Some(
                Rule::new(Freq::Weekly)
                    .with_interval(2)
                    .with_by_day(vec![ByDay::every(Weekday::Fri)]),
            );
        });
    }
    if let Ok(e) = Event::create(
        &ids(),
        "Lunch with Ana",
        day(Weekday::Wed),
        at(12, 30),
        at(13, 30),
        None,
    ) {
        add(e, "", &|e: &mut Event| {
            e.location = String::from("Corner cafe")
        });
    }
    if let Ok(e) = Event::create(
        &ids(),
        "Dentist",
        day(Weekday::Thu),
        at(16, 0),
        at(16, 45),
        None,
    ) {
        add(e, "", &|e: &mut Event| e.reminder = Some(60));
    }
    if let Ok(e) = Event::create(
        &ids(),
        "Yoga",
        day(Weekday::Tue),
        at(18, 0),
        at(19, 0),
        None,
    ) {
        add(e, "", &|e: &mut Event| {
            e.repeat = Some(Rule::new(Freq::Weekly))
        });
    }
    let next_friday = day(Weekday::Fri) + Duration::days(7);
    if let Ok(e) = Event::create_all_day(
        &ids(),
        "Long weekend",
        next_friday,
        next_friday + Duration::days(2),
    ) {
        add(e, "", &|_: &mut Event| {});
    }
    let first = today.with_day(1).unwrap_or(today);
    if let Ok(e) = Event::create_all_day(&ids(), "Rent", first, first) {
        add(e, "", &|e: &mut Event| {
            e.repeat = Some(Rule::new(Freq::Monthly))
        });
    }
    out
}

/// One timed event of [`showcase`]: its title, weekday, start and end (hour, minute), the calendar (an index into the showcase's
/// calendars, none: the default one), its place, its people and its notes.
type Timed = (&'static str, Weekday, (u32, u32), (u32, u32), Option<usize>, &'static str, &'static [&'static str], &'static str);

/// The calendars of [`showcase`], with ids drawn from `ids`: Work, Product, Events and Family.
#[must_use]
pub fn showcase_calendars(mut ids: impl FnMut() -> String) -> Vec<Calendar> {
    [
        ("Work", Colour::Green),
        ("Product", Colour::Purple),
        ("Events", Colour::Orange),
        ("Family", Colour::Teal),
    ]
    .into_iter()
    .map(|(name, colour)| Calendar {
        id: ids(),
        name: name.to_string(),
        colour,
    })
    .collect()
}

/// A busy week around `today` in the four calendars of [`showcase_calendars`] (in that order), for the
/// pictures of the app: people, rooms, a room link, events that overlap, all-day and several-day
/// events, a reminder. Every name and address is made up (`example.org` is reserved for that).
#[must_use]
pub fn showcase(today: NaiveDate, calendars: &[Calendar], mut ids: impl FnMut() -> String) -> Vec<Event> {
    let monday = week::week_start(today, Weekday::Mon);
    let day = |weekday: Weekday| monday + Duration::days(i64::from(weekday.num_days_from_monday()));
    let calendar = |n: usize| calendars.get(n).map(|c| c.id.clone()).unwrap_or_default();
    let people = |who: &[&str]| -> Vec<String> { who.iter().map(|n| format!("{n}@example.org")).collect() };
    let mut out = Vec::new();
    // (title, weekday, from, to, calendar index or none = the default calendar, place, who, notes)
    let timed: [Timed; 13] = [
        ("Roadmap planning", Weekday::Mon, (10, 30), (12, 0), Some(1), "Room 2", &["anna.berger", "bernd.keller", "carla.novak"], "Q1 themes, the release train, what we drop."),
        ("Design review", Weekday::Mon, (13, 0), (14, 0), Some(1), "Room 4", &["anna.berger", "dario.silva"], ""),
        ("Interview: front-end role", Weekday::Mon, (13, 30), (14, 30), Some(0), "Room 1", &["carla.novak"], ""),
        ("1:1 with Carla", Weekday::Tue, (11, 0), (11, 30), Some(0), "", &["carla.novak"], ""),
        ("Workshop: Q1 goals", Weekday::Wed, (10, 0), (12, 30), Some(2), "Studio B", &["anna.berger", "bernd.keller", "carla.novak", "dario.silva"], "Bring your top three goals."),
        ("Lunch with Ana", Weekday::Wed, (12, 30), (13, 30), None, "Corner cafe", &[], ""),
        ("Release review", Weekday::Wed, (17, 30), (18, 30), Some(1), "Terminal 1", &["anna.berger", "bernd.keller"], ""),
        ("Sprint review", Weekday::Thu, (10, 0), (11, 0), Some(0), "Room 4", &["anna.berger", "bernd.keller", "carla.novak", "dario.silva"], ""),
        ("Dentist", Weekday::Thu, (16, 0), (16, 45), None, "", &[], ""),
        ("Team demo", Weekday::Fri, (14, 0), (15, 0), Some(1), "Room 2", &["anna.berger", "bernd.keller", "carla.novak"], ""),
        ("Birthday dinner for Bernd", Weekday::Fri, (19, 0), (22, 0), Some(3), "Trattoria Roma", &["bernd.keller"], ""),
        ("Climbing", Weekday::Sat, (10, 0), (12, 0), Some(3), "The boulder hall", &["ana.mora"], ""),
        ("Yoga", Weekday::Tue, (18, 0), (19, 0), None, "", &[], ""),
    ];
    for (title, weekday, from, to, cal, place, who, notes) in timed {
        let Ok(mut e) = Event::create(&ids(), title, day(weekday), at(from.0, from.1), at(to.0, to.1), None) else {
            continue;
        };
        e.calendar = cal.map(calendar).unwrap_or_default();
        e.location = place.to_string();
        e.attendees = people(who);
        e.notes = notes.to_string();
        if title == "Roadmap planning" {
            e.reminder = Some(15);
        }
        if title == "Dentist" {
            e.reminder = Some(60);
        }
        if title == "Yoga" {
            e.repeat = Some(Rule::new(Freq::Weekly));
        }
        if let Ok(e) = e.check() {
            out.push(e);
        }
    }
    // the stand-up, every weekday, with the room link of the team's meeting
    if let Ok(mut e) = Event::create(&ids(), "Team standup", day(Weekday::Mon), at(9, 30), at(9, 45), None) {
        e.calendar = calendar(0);
        e.attendees = people(&["anna.berger", "bernd.keller", "carla.novak"]);
        e.repeat = Some(
            Rule::new(Freq::Weekly).with_by_day(
                [Weekday::Mon, Weekday::Tue, Weekday::Wed, Weekday::Thu, Weekday::Fri]
                    .into_iter()
                    .map(ByDay::every)
                    .collect(),
            ),
        );
        if let Ok(e) = e.check() {
            out.push(e);
        }
    }
    // a customer call with a room of AzMeet
    if let Ok(mut e) = Event::create(&ids(), "Customer call: Northwind", day(Weekday::Tue), at(15, 0), at(16, 0), None) {
        e.calendar = calendar(0);
        e.attendees = people(&["anna.berger", "dana.reyes"]);
        e.meeting = Some(event::Meeting {
            link: String::from("azlin://meet/a2h859hyqkfaa11nhzxfh3gd7f"),
            server: String::from("https://meet.example.org"),
            code: String::from("4k7-29q"),
            expires: String::new(),
            starts_at: String::new(),
            ends_at: String::new(),
            pending: false,
        });
        if let Ok(e) = e.check() {
            out.push(e);
        }
    }
    // all-day and several-day events
    if let Ok(mut e) = Event::create_all_day(&ids(), "DevDays, Berlin", day(Weekday::Wed), day(Weekday::Fri)) {
        e.calendar = calendar(2);
        e.location = String::from("Berlin");
        out.push(e);
    }
    if let Ok(mut e) = Event::create_all_day(&ids(), "Hiking day", day(Weekday::Sun), day(Weekday::Sun)) {
        e.calendar = calendar(3);
        out.push(e);
    }
    let first = today.with_day(1).unwrap_or(today);
    if let Ok(mut e) = Event::create_all_day(&ids(), "Rent", first, first) {
        e.repeat = Some(Rule::new(Freq::Monthly));
        out.push(e);
    }
    out
}

/// The sample's calendars and events in `language`: their German is in `sample_de.rs`.
pub fn say(language: &str, calendars: &mut [Calendar], events: &mut [Event]) {
    let say = |text: &mut String| azul_appkit::sample::say(language, text, GERMAN);
    calendars.iter_mut().for_each(|c| say(&mut c.name));
    for e in events {
        say(&mut e.title);
        say(&mut e.location);
        say(&mut e.notes);
    }
}

/// Puts the sample into the data folder's drive unless it holds events already; answers how many
/// events were written. The sample is in `language`.
pub fn write(drive: &dyn Drive, today: NaiveDate, language: &str) -> Result<usize, DriveError> {
    if !event::load(drive).0.is_empty() {
        return Ok(0);
    }
    let mut work = work_calendar(&calendars::new_calendar_id());
    let mut events = sample_events(today, &work.id, event::new_event_id);
    say(language, std::slice::from_mut(&mut work), &mut events);
    drive.put(&calendars::object_key(&work.id), calendars::to_json(&work).as_bytes())?;
    for e in &events {
        drive.put(&event::object_key(&e.id), event::to_json(e).as_bytes())?;
    }
    Ok(events.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{test_dir::TempDir, views};

    const WORK: &str = "9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";

    fn counter() -> impl FnMut() -> String {
        let mut n = 0u32;
        move || {
            n += 1;
            format!("00000000-0000-4000-8000-{n:012}")
        }
    }

    #[test]
    fn the_sample_fills_every_view_of_todays_week() {
        let today = NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();
        let events = sample_events(today, WORK, counter());
        assert_eq!(events.len(), 7);
        let (from, to) = views::visible_range(views::ViewKind::Week, today, Weekday::Mon);
        let week = views::occurrences(&events, from, to, |_| true);
        // five standups, the review, lunch, the dentist, yoga, and the rent on 1 October
        assert_eq!(week.len(), 10, "{week:?}");
        assert!(events.iter().any(|e| e.all_day && e.span_days() == 2));
        assert_eq!(events.iter().filter(|e| e.calendar == WORK).count(), 2);
        // and the next week has the long weekend and the standups again
        let next = views::occurrences(
            &events,
            from + Duration::days(7),
            to + Duration::days(7),
            |_| true,
        );
        assert!(next.iter().any(|o| events[o.index].title == "Long weekend"));
        assert!(
            next.iter()
                .filter(|o| events[o.index].title == "Team standup")
                .count()
                == 5
        );
    }

    /// `--sample` writes through the data folder's drive (the same drive the start reads).
    #[test]
    fn the_sample_is_put_through_the_drive_only_into_an_empty_calendar() {
        use azul_storage::{LocalDrive, ScopedDrive};
        let root = TempDir::create();
        let drive = ScopedDrive::new(LocalDrive::new(&root.0), "calendar/", true).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();
        assert_eq!(write(&drive, today, "en").unwrap(), 7);
        assert_eq!(event::load(&drive).0.len(), 7);
        assert_eq!(calendars::load(&drive).len(), 2);
        assert!(root.0.join("calendar").join("events").is_dir(), "under the drive's folder");
        assert_eq!(write(&drive, today, "en").unwrap(), 0);
        assert_eq!(event::load(&drive).0.len(), 7);
    }
}
