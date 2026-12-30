//! The small value types of the entitlement engine: [`AccountId`] (the one id of `azlin_keys`, re-exported),
//! [`TierId`], [`EventId`] and [`Day`] (planning/architecture.md 5.3 `account_id`, 5.11 `period_until` and
//! `issued_at`, 4.1 "the provider's event id"; build unit S13, lane W1-S13a; COMMON-W1R R3 a and the 0R addendum of
//! the brief: this module "re-exports them and keeps only `TierId` and `EventId`").
//!
//! D37 (planning/architecture.md 5.11 "Consumer entitlements stay unlinkable to their payer"): nothing here names
//! a payer. An [`EventId`] is a once-only KEY (a spent token's hash, a provider event id's hash, a voucher code's
//! hash), never the thing it was made from.

use azlin_proto::units::{Clock, Days, UnixSecs};
use azlin_regbase::{DayStart, LeaderTime};

/// The account's id: `azlin_keys::AccountId`, the one definition of the engine (COMMON-W1R R3 a, conflict C-04).
///
/// Caller: every module of this crate.
pub use azlin_keys::AccountId;

/// The most bytes of a [`TierId`]: the price ladder's ids are their sizes (`500GB`, `1TB`), far below it.
///
/// Caller: [`TierId::new`] in this crate.
pub const MAX_TIER_ID: usize = 32;

/// Seconds in a day (UTC has no leap seconds in Unix time).
const SECS_PER_DAY: u32 = 86_400;

/// Why a text is no [`TierId`].
///
/// Seam: the error of [`TierId::new`]; first caller is S13g's `PlanBook` builder (S13-INT-3), which reads the price
/// ladder's tier ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum IdError {
    /// A tier id has 1 to [`MAX_TIER_ID`] bytes.
    #[error("a tier id has 1 to 32 bytes")]
    TierLength,
    /// A tier id is ASCII letters, digits, `.`, `_` and `-`.
    #[error("a tier id is ASCII letters, digits, '.', '_' and '-'")]
    TierChar,
}

/// A tier of the price table (`1TB`, `team-5tb`): what an account's plan is called. The plan's facts (quota, seats,
/// features) are the [`PlanBook`](crate::PlanBook)'s, resolved from this id; the ledger never keeps a plan of its own.
///
/// Seam: first caller is S13g's `PlanBook` builder (S13-INT-3) and the `accounts` database's `tier` column
/// (S13-INT-3's SQL `AccountStore`).
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TierId(String);

/// Caller: [`PlanTable`](crate::PlanTable) and the ledger in this crate.
impl TierId {
    /// The tier named `text`.
    ///
    /// # Errors
    ///
    /// [`IdError::TierLength`] for an empty text or one over [`MAX_TIER_ID`] bytes, [`IdError::TierChar`] for any
    /// byte outside ASCII letters, digits, `.`, `_` and `-`.
    pub fn new(text: &str) -> Result<TierId, IdError> {
        if text.is_empty() || text.len() > MAX_TIER_ID {
            return Err(IdError::TierLength);
        }
        let plain = text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
        if !plain {
            return Err(IdError::TierChar);
        }
        Ok(TierId(text.to_owned()))
    }

    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for TierId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::fmt::Debug for TierId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("TierId").field(&self.0).finish()
    }
}

/// The once-only key of an event: the hash of a spent period token, of a provider's event id, of a voucher or a cash
/// code. "The same id twice is one effect." It names the EVENT, never a payer (D37); the 32 bytes are made by the
/// integration, one hash per kind of source.
///
/// Seam: first caller is S13-INT-3 (`blind::redeem`, the webhook handlers, the voucher and cash redeemers), which
/// hash their own once-only keys into it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventId([u8; 32]);

/// Seam: first caller is S13-INT-3 (the hash of the event's own once-only key goes in) and the ledger's `seen` ring.
impl EventId {
    /// The id with these 32 bytes.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> EventId {
        EventId(bytes)
    }

    /// The 32 bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for EventId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // the first four bytes name it in a log; the rest is not needed to tell two apart
        let head: Vec<u8> = self.0.iter().take(4).copied().collect();
        write!(f, "EventId({}..)", azlin_proto::hex(&head))
    }
}

/// A day: whole days since 1970-01-01 UTC. The signed bytes of an entitlement carry day starts only (D37: nothing
/// links an entitlement to the moment of a payment), so every time the ledger keeps or signs is a `Day`.
///
/// The registry counts the same days by their first second ([`DayStart`]): [`Day::start`] and [`Day::from_start`] go from
/// one to the other. The service's clock is read once a day with [`Day::of`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Day(u32);

/// Caller: the ledger, the daily pass and the outbox of this crate.
impl Day {
    /// The day `n` days after 1970-01-01.
    #[must_use]
    pub const fn new(n: u32) -> Day {
        Day(n)
    }

    /// Days since 1970-01-01.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }

    /// `span` days later; none when the number of days does not fit (a ledger says
    /// [`LedgerError::DayOverflow`](crate::LedgerError::DayOverflow)).
    #[must_use]
    pub fn plus(self, span: Days) -> Option<Day> {
        self.0.checked_add(span.get()).map(Day)
    }

    /// `span` days earlier, stopping at day 0 (the epoch): a period shortened by a refund never goes before 1970.
    #[must_use]
    pub fn saturating_minus(self, span: Days) -> Day {
        Day(self.0.saturating_sub(span.get()))
    }

    /// How many days after `earlier` this is; none when `earlier` is later.
    #[must_use]
    pub fn since(self, earlier: Day) -> Option<Days> {
        self.0.checked_sub(earlier.0).map(Days::new)
    }

    /// The day a unix time falls on; none for a time before 1970 or past the last day that fits.
    #[must_use]
    pub fn of<C: Clock>(time: UnixSecs<C>) -> Option<Day> {
        // where a day begins is `azlin_proto::time::day_start`'s, the one derivation (D37); a time before 1970 has a
        // negative day number and no `Day`
        let start = azlin_proto::time::day_start(time.get());
        match u32::try_from(start / i64::from(SECS_PER_DAY)) {
            Ok(days) => Some(Day(days)),
            Err(_) => None,
        }
    }

    /// The first second of the day (00:00 UTC), as the registry writes a day. Example: day 1 is the second 86,400.
    #[must_use]
    pub fn start(self) -> DayStart {
        DayStart::of(LeaderTime::from_secs(
            u64::from(self.0) * u64::from(SECS_PER_DAY),
        ))
    }

    /// The day that begins at `start`; none past the last day that fits.
    #[must_use]
    pub fn from_start(start: DayStart) -> Option<Day> {
        u32::try_from(start.start().as_secs() / u64::from(SECS_PER_DAY))
            .ok()
            .map(Day)
    }
}

impl std::fmt::Debug for Day {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Day({})", self.0)
    }
}

impl std::fmt::Display for Day {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}
