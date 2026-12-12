//! When a hook runs: every hour, day, week or month, in the local time of the computer. One
//! description renders in the words of each scheduler (systemd `OnCalendar`, a cron line, and later
//! the launchd and Task Scheduler forms), so the schedulers never disagree about what was asked.

use super::exit::Failure;

/// How often.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Every {
    Hour,
    Day,
    Week,
    Month,
}

/// A time of the week, hour, minute and day of the month, in local time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Schedule {
    pub every: Every,
    pub hour: u8,
    pub minute: u8,
    /// 0 is Monday, 6 is Sunday. Used by `Every::Week`.
    pub weekday: u8,
    /// 1 to 28. Used by `Every::Month`.
    pub day: u8,
}

/// The default minute and hour. Not on the hour: a whole fleet that starts at :00 starts together.
pub const DEFAULT_AT: &str = "03:15";
/// The default minute of an hourly hook.
pub const DEFAULT_MINUTE: u8 = 15;

static WEEKDAYS: [(&str, &str, &str); 7] = [
    ("mon", "monday", "Mon"),
    ("tue", "tuesday", "Tue"),
    ("wed", "wednesday", "Wed"),
    ("thu", "thursday", "Thu"),
    ("fri", "friday", "Fri"),
    ("sat", "saturday", "Sat"),
    ("sun", "sunday", "Sun"),
];

fn bad(text: String) -> Failure {
    Failure::usage(text)
}

fn number(text: &str, max: u8, what: &str) -> Result<u8, Failure> {
    text.parse::<u8>()
        .ok()
        .filter(|n| *n <= max)
        .ok_or_else(|| bad(format!("{what}: \"{text}\" is not a number from 0 to {max}")))
}

fn clock(text: &str) -> Result<(u8, u8), Failure> {
    let Some((hour, minute)) = text.split_once(':') else {
        return Err(bad(format!("--at takes a time as HH:MM, for example 03:15, not \"{text}\"")));
    };
    Ok((number(hour, 23, "--at (the hour)")?, number(minute, 59, "--at (the minute)")?))
}

/// The schedule of the flags `--every`, `--at` and `--on`.
///
/// # Errors
///
/// A usage failure (64) for a word or a number that is not one of the forms.
pub fn parse(every: Option<&str>, at: Option<&str>, on: Option<&str>) -> Result<Schedule, Failure> {
    let every = match every.unwrap_or("day") {
        "hour" | "hourly" => Every::Hour,
        "day" | "daily" => Every::Day,
        "week" | "weekly" => Every::Week,
        "month" | "monthly" => Every::Month,
        other => return Err(bad(format!("--every takes hour, day, week or month, not \"{other}\""))),
    };
    let (hour, minute) = match (every, at) {
        (Every::Hour, None) => (0, DEFAULT_MINUTE),
        (Every::Hour, Some(text)) => {
            let minute = text.strip_prefix(':').unwrap_or(text);
            (0, number(minute, 59, "--at (the minute of the hour, for example :15)")?)
        }
        (_, None) => clock(DEFAULT_AT)?,
        (_, Some(text)) => clock(text)?,
    };
    let mut schedule = Schedule {
        every,
        hour,
        minute,
        weekday: 6,
        day: 1,
    };
    match (every, on) {
        (Every::Week, Some(word)) => {
            let lower = word.to_ascii_lowercase();
            schedule.weekday = WEEKDAYS
                .iter()
                .position(|(short, long, _)| *short == lower || *long == lower)
                .and_then(|i| u8::try_from(i).ok())
                .ok_or_else(|| bad(format!("--on takes a weekday like mon or sunday for --every week, not \"{word}\"")))?;
        }
        (Every::Month, Some(text)) => {
            schedule.day = text
                .parse::<u8>()
                .ok()
                .filter(|d| (1..=28).contains(d))
                .ok_or_else(|| bad(format!("--on takes a day of the month from 1 to 28 for --every month, not \"{text}\"")))?;
        }
        (Every::Hour | Every::Day, Some(_)) => {
            return Err(bad("--on goes with --every week (a weekday) or --every month (a day from 1 to 28)".to_string()));
        }
        (_, None) => {}
    }
    Ok(schedule)
}

impl Schedule {
    fn weekday_name(&self) -> &'static str {
        WEEKDAYS.get(usize::from(self.weekday)).map_or("Sun", |w| w.2)
    }

    /// For people: `every day at 03:15`.
    #[must_use]
    pub fn describe(&self) -> String {
        match self.every {
            Every::Hour => format!("every hour at minute {:02}", self.minute),
            Every::Day => format!("every day at {:02}:{:02}", self.hour, self.minute),
            Every::Week => format!("every {} at {:02}:{:02}", self.weekday_name(), self.hour, self.minute),
            Every::Month => format!("on day {} of every month at {:02}:{:02}", self.day, self.hour, self.minute),
        }
    }

    /// The `OnCalendar=` value of a systemd timer.
    #[must_use]
    pub fn on_calendar(&self) -> String {
        match self.every {
            Every::Hour => format!("*-*-* *:{:02}:00", self.minute),
            Every::Day => format!("*-*-* {:02}:{:02}:00", self.hour, self.minute),
            Every::Week => format!("{} *-*-* {:02}:{:02}:00", self.weekday_name(), self.hour, self.minute),
            Every::Month => format!("*-*-{:02} {:02}:{:02}:00", self.day, self.hour, self.minute),
        }
    }

    /// The keys of a launchd `StartCalendarInterval`, with their numbers, in the order of the plist.
    #[must_use]
    pub fn launchd_interval(&self) -> Vec<(&'static str, u8)> {
        match self.every {
            Every::Hour => vec![("Minute", self.minute)],
            Every::Day => vec![("Hour", self.hour), ("Minute", self.minute)],
            // launchd counts Sunday as 0 (and 7), Monday as 1.
            Every::Week => vec![("Weekday", (self.weekday + 1) % 7), ("Hour", self.hour), ("Minute", self.minute)],
            Every::Month => vec![("Day", self.day), ("Hour", self.hour), ("Minute", self.minute)],
        }
    }

    /// The five time fields of a cron line.
    #[must_use]
    pub fn cron_fields(&self) -> String {
        match self.every {
            Every::Hour => format!("{} * * * *", self.minute),
            Every::Day => format!("{} {} * * *", self.minute, self.hour),
            // cron counts Sunday as 0, and Monday as 1.
            Every::Week => format!("{} {} * * {}", self.minute, self.hour, (self.weekday + 1) % 7),
            Every::Month => format!("{} {} {} * *", self.minute, self.hour, self.day),
        }
    }
}
