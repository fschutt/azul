//! The journal added up again: what the balance, the holds and the debt must be. A server runs it
//! over the stored rows every night and compares.

use std::fmt;

use crate::{
    amount::Micros,
    ledger::{ChargeEnd, Row, RowKind, Scope},
};

impl RowKind {
    /// The word a stored row carries.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            RowKind::Deposit { .. } => "deposit",
            RowKind::Hold { .. } => "hold",
            RowKind::Settle { .. } => "settle",
            RowKind::Release { .. } => "release",
            RowKind::StorageDay { .. } => "storage_day",
            RowKind::Limit { .. } => "limit",
            RowKind::Refund => "refund",
            RowKind::Returned => "returned",
            RowKind::Reversal { .. } => "reversal",
            RowKind::AutoSet { .. } => "auto_set",
            RowKind::AutoStart => "auto_start",
            RowKind::AutoEnd { .. } => "auto_end",
            RowKind::Collected => "collected",
        }
    }

    /// The second amount of the row: what a deposit paid of a debt, what a settle released, what
    /// a storage day or a reversal left owed.
    #[must_use]
    pub fn extra(&self) -> Micros {
        match self {
            RowKind::Deposit { owed_paid } => *owed_paid,
            RowKind::Settle { released, .. } => *released,
            RowKind::StorageDay { owed, .. } | RowKind::Reversal { owed } => *owed,
            _ => Micros::ZERO,
        }
    }

    /// What the row is about, for a person: a job, the day of the storage, the scope of a limit.
    #[must_use]
    pub fn subject(&self) -> String {
        match self {
            RowKind::Hold { job, .. } | RowKind::Settle { job, .. } | RowKind::Release { job, .. } => job.clone(),
            RowKind::StorageDay { of, .. } => of.to_string(),
            RowKind::Limit { scope, on } => {
                let of = match scope {
                    Scope::Account => "account".to_string(),
                    Scope::Project(p) => format!("project {p}"),
                    // the whole id: a refusal's text shortens it
                    Scope::Member(m) => format!("member {m}"),
                };
                format!("{of}{}", if *on { "" } else { " off" })
            }
            RowKind::AutoSet { on } => if *on { "on" } else { "off" }.to_string(),
            RowKind::AutoEnd { end } => match end {
                ChargeEnd::Paid => "paid",
                ChargeEnd::Failed => "failed",
                ChargeEnd::Dropped => "dropped",
            }
            .to_string(),
            _ => String::new(),
        }
    }

    /// The project of the row, where it has one.
    #[must_use]
    pub fn project(&self) -> &str {
        match self {
            RowKind::Hold { project, .. } | RowKind::Settle { project, .. } | RowKind::StorageDay { project, .. } => project,
            _ => "",
        }
    }
}

/// A row as a journal keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line<'a> {
    pub seq: u64,
    pub kind: &'a str,
    pub amount: u64,
    pub extra: u64,
    pub balance: u64,
    pub held: u64,
    pub owed: u64,
}

impl<'a> Line<'a> {
    #[must_use]
    pub fn of(row: &'a Row) -> Line<'a> {
        Line {
            seq: row.seq,
            kind: row.kind.name(),
            amount: row.amount.0,
            extra: row.kind.extra().0,
            balance: row.balance.0,
            held: row.held.0,
            owed: row.owed.0,
        }
    }
}

/// The sums after a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sum {
    pub seq: u64,
    pub balance: i128,
    pub held: i128,
    pub owed: i128,
}

/// Where a journal stops adding up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wrong {
    /// A row is missing or doubled.
    Seq { want: u64, got: u64 },
    Kind { seq: u64, kind: String },
    /// The row's own balance, held or owed is not the sum of the rows, or one of them is below zero.
    Sum { seq: u64 },
}

impl fmt::Display for Wrong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Wrong::Seq { want, got } => write!(f, "row {want} is missing (row {got} follows)"),
            Wrong::Kind { seq, kind } => write!(f, "row {seq} has the unknown kind {kind:?}"),
            Wrong::Sum { seq } => write!(f, "row {seq} is not the sum of the rows before it"),
        }
    }
}

impl Sum {
    /// The sums after `line`.
    ///
    /// # Errors
    /// [`Wrong`]: the journal does not add up at this row.
    pub fn add(self, line: &Line<'_>) -> Result<Sum, Wrong> {
        if line.seq != self.seq + 1 {
            return Err(Wrong::Seq { want: self.seq + 1, got: line.seq });
        }
        let (amount, extra) = (i128::from(line.amount), i128::from(line.extra));
        let (balance, held, owed) = match line.kind {
            "deposit" => (amount - extra, 0, -extra),
            "hold" => (0, amount, 0),
            "settle" => (-amount, -(amount + extra), 0),
            "release" => (0, -amount, 0),
            "storage_day" | "reversal" => (-(amount - extra), 0, extra),
            "refund" => (-amount, 0, 0),
            "returned" => (amount, 0, 0),
            "collected" => (-amount, 0, -amount),
            "limit" | "auto_set" | "auto_start" | "auto_end" => (0, 0, 0),
            other => return Err(Wrong::Kind { seq: line.seq, kind: other.chars().take(40).collect() }),
        };
        let sum = Sum { seq: line.seq, balance: self.balance + balance, held: self.held + held, owed: self.owed + owed };
        let same = sum.balance == i128::from(line.balance) && sum.held == i128::from(line.held) && sum.owed == i128::from(line.owed);
        if !same || sum.held > sum.balance {
            return Err(Wrong::Sum { seq: line.seq });
        }
        Ok(sum)
    }
}

#[cfg(test)]
#[path = "audit_test.rs"]
mod tests;
