//! What the servers say about the account itself, as text and as JSON: "The account is paid until 2027-01-14."
//!
//! Every command for an account on Azlin servers prints the text on standard error, so that a person reads it and a script that takes the
//! answer from standard output does not stumble over it. `azdrive cloud refresh --json` has it as a value.

use azcloud_kit::devices::AccountNotice;
use serde_json::{json, Value};

use super::servers::day_of;

/// One line for a person. A day begins at midnight in UTC.
pub(super) fn text_of(notice: AccountNotice) -> String {
    match notice {
        AccountNotice::EndsSoon { ends_on } => format!("the account is paid until {}", day_of(ends_on)),
        AccountNotice::Ended { ended_on, read_only_from } => format!(
            "the account was paid until {}. From {} on it takes no new files until somebody pays",
            day_of(ended_on),
            day_of(read_only_from)
        ),
        AccountNotice::ReadOnly { ended_on } => format!(
            "the account was paid until {}, and it takes no new files until somebody pays. You can read, copy and delete everything",
            day_of(ended_on)
        ),
        AccountNotice::Banned { closes_on } => format!(
            "the account is banned and takes no new files. Its files can be copied until {}, and nobody opens it from that day on",
            day_of(closes_on)
        ),
        AccountNotice::Archived => String::from(
            "the account is archived: its files are in an offline copy, and none opens here. You can delete the account or stop its deletion",
        ),
    }
}

/// The same for a program.
pub(super) fn value_of(notice: AccountNotice) -> Value {
    match notice {
        AccountNotice::EndsSoon { ends_on } => json!({"kind": "ends_soon", "ends_on": day_of(ends_on)}),
        AccountNotice::Ended { ended_on, read_only_from } => {
            json!({"kind": "ended", "ended_on": day_of(ended_on), "read_only_from": day_of(read_only_from)})
        }
        AccountNotice::ReadOnly { ended_on } => json!({"kind": "read_only", "ended_on": day_of(ended_on)}),
        AccountNotice::Banned { closes_on } => json!({"kind": "banned", "closes_on": day_of(closes_on)}),
        AccountNotice::Archived => json!({"kind": "archived"}),
    }
}

#[cfg(test)]
#[path = "notice_test.rs"]
mod notice_test;
