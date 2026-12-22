//! Why the ledger refused an event, and the one line a person reads about it.

use std::fmt;

use azlin_contract::{credits::PACKS, Currency};

use crate::{
    amount::{Micros, Round, PER_UNIT},
    day::Month,
    ledger::Scope,
};

/// What stopped a hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bound {
    /// The balance minus the open holds.
    Balance,
    /// The account's monthly limit.
    AccountLimit,
    /// The project's monthly limit.
    ProjectLimit,
    /// The monthly limit of the member whose machine asks.
    MemberLimit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// A hold that does not fit: the job is refused before it starts.
    Spend {
        bound: Bound,
        /// The smallest hold the job needs.
        needed: Micros,
        /// What the bound leaves.
        left: Micros,
        /// For a limit: what the month used so far, open holds included.
        used: Micros,
        /// For a limit: the limit.
        limit: Micros,
        month: Month,
        project: String,
        /// The device id of the member whose machine asks.
        member: Option<String>,
    },
    /// An app grant (an agent, a pipeline) asked to raise a limit or to switch it off.
    OwnerOnly { scope: Scope },
    /// A limit above [`crate::MAX_LIMIT`].
    LimitTooHigh { max: Micros },
    /// A hold id the ledger holds no open hold for (settled, released, or unknown).
    UnknownHold { hold: u64 },
    /// A project or namespace name outside 1 to 128 printable ASCII characters.
    BadName { name: String },
    /// The ledger already holds the most projects or open holds it keeps.
    Full { what: &'static str, max: usize },
    /// A refund larger than what is available.
    RefundAboveAvailable { available: Micros },
    /// The account is in another currency, fixed by its first top-up.
    Currency { account: Currency, asked: Currency },
    /// Only an owner device switches the automatic top-up on.
    AutoOwnerOnly,
    /// The automatic top-up without an amount, a threshold, or room for one charge a month.
    AutoAmounts,
    /// No automatic charge is due, or none of this name is under way.
    AutoNotDue,
    /// An amount that overflows.
    Overflow,
}

impl Refusal {
    /// The exit code of azci: 9 for a spend refusal (compute-api's `quota_exceeded`), 2 for the
    /// others.
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        match self {
            Refusal::Spend { .. } => 9,
            _ => 2,
        }
    }

    /// The one line for a person, with the command that changes it.
    #[must_use]
    pub fn message(&self, currency: &Currency) -> String {
        let cur = currency.as_str();
        match self {
            Refusal::Spend { bound: Bound::Balance, needed, left, .. } => format!(
                "Balance too low: {} {cur} available, the job needs {} {cur} held. Job not started. Top up: azci credits topup {}",
                left.short(Round::Down),
                needed.short(Round::Up),
                suggested_topup(*needed),
            ),
            // a member cannot raise its own limit, so the line names who can
            Refusal::Spend { bound: Bound::MemberLimit, used, limit, month, member, .. } => format!(
                "Spend limit reached: {} of {} {cur} used in {} (member {}). Job not started. An owner device raises it.",
                used.short(Round::Up),
                limit.short(Round::Down),
                month.name(),
                short_id(member.as_deref().unwrap_or("")),
            ),
            Refusal::Spend { bound, used, limit, month, project, needed, .. } => {
                let (whose, flag) = match bound {
                    Bound::ProjectLimit => (format!("project {project}"), format!(" --project {project}")),
                    _ => ("account".to_string(), String::new()),
                };
                format!(
                    "Spend limit reached: {} of {} {cur} used in {} ({whose}). Job not started. Raise: azci credits limit {}{flag}",
                    used.short(Round::Up),
                    limit.short(Round::Down),
                    month.name(),
                    suggested_limit(*limit, *used, *needed),
                )
            }
            Refusal::OwnerOnly { scope } => format!(
                "Limit unchanged: only an owner device raises the limit of the {scope} or switches it off."
            ),
            Refusal::LimitTooHigh { max } => {
                format!("Limit above the largest one of {} {cur}.", max.text(0, Round::Down))
            }
            Refusal::UnknownHold { hold } => format!("Hold {hold} is closed or unknown."),
            Refusal::BadName { name } => format!(
                "Name {:?} is outside 1 to 128 printable ASCII characters.",
                name.chars().take(40).collect::<String>()
            ),
            Refusal::Full { what, max } => format!("The account holds the most {what} it keeps ({max})."),
            Refusal::RefundAboveAvailable { available } => {
                format!("Refund above the available {} {cur}.", available.short(Round::Down))
            }
            Refusal::Currency { account, asked } => {
                format!("The account is in {}; a top-up in {} does not fit it.", account.as_str(), asked.as_str())
            }
            Refusal::AutoOwnerOnly => "Only an owner device switches the automatic top-up on.".to_string(),
            Refusal::AutoAmounts => {
                "An automatic top-up needs an amount, a balance below which it starts, and a monthly maximum of at least one charge.".to_string()
            }
            Refusal::AutoNotDue => "No automatic top-up is due.".to_string(),
            Refusal::Overflow => "Amount out of range.".to_string(),
        }
    }
}

/// The first twelve characters of a device id, as azci shows it.
fn short_id(id: &str) -> String {
    id.chars().take(12).collect()
}

/// Twice the limit, or more when the job needs more, in whole units.
fn suggested_limit(limit: Micros, used: Micros, needed: Micros) -> u64 {
    let twice = limit.0.saturating_mul(2);
    let enough = used.0.saturating_add(needed.0);
    twice.max(enough).div_ceil(PER_UNIT).max(1)
}

/// The smallest pack that covers the need, else the largest.
fn suggested_topup(needed: Micros) -> u64 {
    let units = needed.0.div_ceil(PER_UNIT);
    PACKS.iter().copied().find(|p| *p >= units).unwrap_or(PACKS[PACKS.len() - 1])
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Scope::Account => f.write_str("account"),
            Scope::Project(name) => write!(f, "project {name}"),
            Scope::Member(id) => write!(f, "member {}", short_id(id)),
        }
    }
}

#[cfg(test)]
#[path = "refusal_test.rs"]
mod tests;
