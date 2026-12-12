//! Dates of JMAP (`2026-12-09T10:00:00Z`) and the clock as a seam.

/// The time now, as a seam: the program passes [`SystemClock`], a test a [`FixedClock`].
pub trait Clock {
    /// Seconds since 1970.
    fn now(&self) -> u64;
}

/// The system clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }
}

/// A clock a test sets and moves.
#[derive(Clone, Debug, Default)]
pub struct FixedClock(std::rc::Rc<std::cell::Cell<u64>>);

impl FixedClock {
    #[must_use]
    pub fn new(at: u64) -> FixedClock {
        FixedClock(std::rc::Rc::new(std::cell::Cell::new(at)))
    }

    pub fn set(&self, at: u64) {
        self.0.set(at);
    }

    pub fn advance(&self, seconds: u64) {
        self.0.set(self.0.get().saturating_add(seconds));
    }
}

impl Clock for FixedClock {
    fn now(&self) -> u64 {
        self.0.get()
    }
}

/// `unix` seconds as `YYYY-MM-DDTHH:MM:SSZ`.
#[must_use]
pub fn format_utc(unix: u64) -> String {
    let days = i64::try_from(unix / 86_400).unwrap_or(0);
    let secs = unix % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        (secs / 60) % 60,
        secs % 60
    )
}

fn number(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// A JMAP date (`YYYY-MM-DDTHH:MM:SS`, an optional fraction, then `Z` or an offset) as seconds
/// since 1970. `None` for anything else, and for a date before 1970.
#[must_use]
pub fn parse_utc(text: &str) -> Option<u64> {
    let text = text.trim();
    let (date, rest) = text.split_once(['T', 't'])?;
    let mut date_parts = date.split('-');
    let y = number(date_parts.next()?)?;
    let m = number(date_parts.next()?)?;
    let d = number(date_parts.next()?)?;
    if date_parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let (clock, offset) = if let Some(clock) = rest.strip_suffix(['Z', 'z']) {
        (clock, 0i64)
    } else {
        let at = rest.rfind(['+', '-'])?;
        let (clock, zone) = rest.split_at(at);
        let sign = if zone.starts_with('-') { -1 } else { 1 };
        let (oh, om) = zone.get(1..)?.split_once(':')?;
        (clock, sign * (number(oh)? * 3600 + number(om)? * 60))
    };
    let clock = clock.split('.').next()?;
    let mut clock_parts = clock.split(':');
    let hh = number(clock_parts.next()?)?;
    let mm = number(clock_parts.next()?)?;
    let ss = number(clock_parts.next()?)?;
    if clock_parts.next().is_some() || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let yy = if m <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let total = days * 86_400 + hh * 3600 + mm * 60 + ss - offset;
    u64::try_from(total).ok()
}
