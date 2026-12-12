//! "2 hours ago", "yesterday", "3 weeks ago": how long before `now` a time lies, in the words of
//! the forge's own pages (picture 01). The steps: seconds under a minute, minutes under an hour,
//! hours under a day, "yesterday" for the next day, days under a week, weeks under 30 days, months
//! under a year, then years. A time after `now` (a clock that runs a little ahead) is "just now".

use azul_appkit::l10n::{t, t_args, Arg};

const SECOND: i64 = 1000;
const MINUTE: i64 = 60 * SECOND;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// How long ago something was, as a count of one unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ago {
    /// Less than 3 seconds, or in the future.
    JustNow,
    Seconds(u64),
    Minutes(u64),
    Hours(u64),
    Yesterday,
    Days(u64),
    Weeks(u64),
    Months(u64),
    Years(u64),
}

/// How long before `now_ms` the time `then_ms` lies (both UTC milliseconds).
#[must_use]
pub fn ago(now_ms: i64, then_ms: i64) -> Ago {
    let age = now_ms.saturating_sub(then_ms);
    let whole = |unit: i64| u64::try_from(age / unit).unwrap_or(0);
    if age < 3 * SECOND {
        Ago::JustNow
    } else if age < MINUTE {
        Ago::Seconds(whole(SECOND))
    } else if age < HOUR {
        Ago::Minutes(whole(MINUTE))
    } else if age < DAY {
        Ago::Hours(whole(HOUR))
    } else if age < 2 * DAY {
        Ago::Yesterday
    } else if age < 7 * DAY {
        Ago::Days(whole(DAY))
    } else if age < 30 * DAY {
        Ago::Weeks(whole(7 * DAY))
    } else if age < 365 * DAY {
        Ago::Months(whole(30 * DAY))
    } else {
        Ago::Years(whole(365 * DAY))
    }
}

impl Ago {
    /// The words, in the language of the window.
    #[must_use]
    pub fn text(self) -> String {
        let count = |key: &str, n: u64| t_args(key, &[("count", Arg::from(n))]);
        match self {
            Ago::JustNow => t("azforge-ago-now"),
            Ago::Seconds(n) => count("azforge-ago-seconds", n),
            Ago::Minutes(n) => count("azforge-ago-minutes", n),
            Ago::Hours(n) => count("azforge-ago-hours", n),
            Ago::Yesterday => t("azforge-ago-yesterday"),
            Ago::Days(n) => count("azforge-ago-days", n),
            Ago::Weeks(n) => count("azforge-ago-weeks", n),
            Ago::Months(n) => count("azforge-ago-months", n),
            Ago::Years(n) => count("azforge-ago-years", n),
        }
    }
}

/// [`ago`] and its words in one call.
#[must_use]
pub fn ago_text(now_ms: i64, then_ms: i64) -> String {
    ago(now_ms, then_ms).text()
}

#[cfg(test)]
#[path = "ago_test.rs"]
mod ago_test;
