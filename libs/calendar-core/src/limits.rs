//! How much of a calendar file is read. An `.ics` file and a shared event file are text of anybody: a length of ten thousand million
//! weeks, a rule whose dates take a day to count, a title of eight megabytes. What is over a number here is left out, and the reader
//! says of which event ([`crate::ics::ImportNote::OverLimit`], [`crate::event::EventError::OverLimit`]).

use chrono::NaiveDate;

use crate::{event::Event, rrule::Rule};

/// The numbers. [`CalendarLimits::standard`] has the ones that AzCalendar reads with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarLimits {
    /// Characters of a title, and of the calendar's name. They are drawn in every view. A long title has about 200.
    pub title_chars: usize,
    /// Characters of a location. A postal address with a link has about 300.
    pub location_chars: usize,
    /// Characters of the notes. An invitation with its legal text has about 10,000.
    pub notes_chars: usize,
    /// Guests of one event. An invitation to a whole company has some hundred.
    pub guests: usize,
    /// Days that a repeating event skips. Ten years of workdays are 2,600.
    pub exceptions: usize,
    /// Days that one event lasts: 27 years. Each of them is drawn. The longest we know is a school year.
    pub days: i64,
    /// Minutes that a reminder comes before the event: a year and a day. The dates of a rule are looked up that far ahead.
    pub reminder_minutes: u32,
    /// What it costs to find the dates of one event's rule ([`Rule::work`]). Every workday, a thousand times, is about 9,000.
    pub repeat_work: u64,
    /// The same for all the events of one file together. Every week on two days is about 300 for each event.
    pub file_repeat_work: u64,
    /// `STANDARD` and `DAYLIGHT` parts of all the time zones of one file. An export with its own zones has about 20.
    pub zone_parts: usize,
    /// Changes of the clock in one time zone. Twice a year from 1601 (Outlook's zones begin there) to 2200 is 1,200.
    pub zone_changes: usize,
}

/// Which number was passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    Title,
    Location,
    Notes,
    Guests,
    /// The event lasts too long.
    Days,
    /// The rule makes too many dates or takes too long to follow, or it has too many exceptions.
    Repeat,
    /// The reminder is too long before the event.
    Reminder,
}

/// Whether something is within the numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extent {
    Whole,
    Over(Limit),
}

impl std::fmt::Display for Limit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Limit::Title => "the title is too long",
            Limit::Location => "the location is too long",
            Limit::Notes => "the notes are too long",
            Limit::Guests => "it has too many attendees",
            Limit::Days => "it lasts too long",
            Limit::Repeat => "it repeats too often",
            Limit::Reminder => "the reminder is too early",
        })
    }
}

impl CalendarLimits {
    /// The numbers AzCalendar and the Bridge read with.
    #[must_use]
    pub const fn standard() -> CalendarLimits {
        CalendarLimits {
            title_chars: 2_000,
            location_chars: 5_000,
            notes_chars: 1_000_000,
            guests: 2_000,
            exceptions: 10_000,
            days: 10_000,
            reminder_minutes: 366 * 24 * 60,
            repeat_work: 100_000,
            file_repeat_work: 5_000_000,
            zone_parts: 1_000,
            zone_changes: 5_000,
        }
    }

    /// Whether `rule`, of an event of `days` days that starts on `first`, is followed in little time.
    #[must_use]
    pub fn repeat(&self, rule: &Rule, first: NaiveDate, days: i64) -> Extent {
        if rule.work(first, days) > self.repeat_work {
            Extent::Over(Limit::Repeat)
        } else {
            Extent::Whole
        }
    }

    /// Whether `event` is within the numbers. Every event passes here, on its way in from a file and on its way out of the editor.
    #[must_use]
    pub fn event(&self, event: &Event) -> Extent {
        let longer = |text: &str, most: usize| text.chars().nth(most).is_some();
        let days = event.span_days();
        let over = [
            (longer(&event.title, self.title_chars), Limit::Title),
            (longer(&event.location, self.location_chars), Limit::Location),
            (longer(&event.notes, self.notes_chars), Limit::Notes),
            (event.attendees.len() > self.guests, Limit::Guests),
            (event.except.len() > self.exceptions, Limit::Repeat),
            (days > self.days, Limit::Days),
            (event.reminder.is_some_and(|minutes| minutes > self.reminder_minutes), Limit::Reminder),
        ];
        if let Some((_, limit)) = over.into_iter().find(|(over, _)| *over) {
            return Extent::Over(limit);
        }
        match &event.repeat {
            Some(rule) => self.repeat(rule, event.date, days),
            None => Extent::Whole,
        }
    }
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod limits_test;
