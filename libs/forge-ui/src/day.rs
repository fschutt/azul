//! Calendar days (UTC) for the headers of a commit list: "Commits on Dec 9, 2026".
//!
//! The conversion is azlin-forge's civil-from-days (proleptic Gregorian calendar, any year the
//! time type holds). The month and its order in the sentence come from the words, so German reads
//! "9. Dez. 2026".

use azul_appkit::l10n::{t_args, Arg};
use azul_forge::time::civil_date;

const DAY_MS: i64 = 86_400_000;

/// Days since 1970-01-01 (UTC) of a time in ms; a time before 1970 gives a negative number.
#[must_use]
pub fn day_number(ms: i64) -> i64 {
    ms.div_euclid(DAY_MS)
}

/// The UTC year, month (1 to 12) and day (1 to 31) of a time in ms.
#[must_use]
pub fn civil(ms: i64) -> (i64, u32, u32) {
    civil_date(ms)
}

/// "Dec 9, 2026" in the language of the words.
#[must_use]
pub fn day_text(ms: i64) -> String {
    let (year, month, day) = civil(ms);
    t_args(
        "azforge-date",
        &[
            ("month", Arg::from(u64::from(month))),
            ("day", Arg::from(u64::from(day))),
            ("year", Arg::from(year.unsigned_abs())),
        ],
    )
}

#[cfg(test)]
#[path = "day_test.rs"]
mod day_test;
