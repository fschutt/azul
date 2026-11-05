//! The marks init writes into `node_boot.upgrade` (REVIEW28 P2-9): one owner of the strings the
//! writers, the watcher's rules and its SQL, and the log shipping agree on. Before, each side held
//! its own copy of the prefixes (`pending:`, `handover:`, `rollback:`, `promoted:`) and each side's
//! tests used their own literal, so a renamed prefix on one side stopped `upgrade-stuck`,
//! `upgrade-rolled-back` and `crash-loop-rollback` from opening and no test noticed.

use std::fmt;

/// A boot that began an update and has not been promoted yet: `pending:<release>`.
pub const PENDING: &str = "pending:";
/// A boot that hands over to the new release: `handover:<release>`.
pub const HANDOVER: &str = "handover:";
/// A rollback: `rollback:<release>` is written by the boot of a release that crash-looped (its own
/// release: a crash loop), or by the boot of the old slot that came up instead (the new release).
pub const ROLLBACK: &str = "rollback:";
/// An update that proved itself and was promoted: `promoted:<release>`.
pub const PROMOTED: &str = "promoted:";

/// What `node_boot.upgrade` says about a boot's update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpgradeMark {
    Pending(String),
    Handover(String),
    Rollback(String),
    Promoted(String),
}

impl UpgradeMark {
    /// The mark in `text`; none for an empty text or a prefix this release does not know.
    pub fn parse(text: &str) -> Option<UpgradeMark> {
        let release = |prefix: &str| text.strip_prefix(prefix).map(str::to_string);
        if let Some(v) = release(PENDING) {
            Some(UpgradeMark::Pending(v))
        } else if let Some(v) = release(HANDOVER) {
            Some(UpgradeMark::Handover(v))
        } else if let Some(v) = release(ROLLBACK) {
            Some(UpgradeMark::Rollback(v))
        } else {
            release(PROMOTED).map(UpgradeMark::Promoted)
        }
    }

    /// The release the mark is about.
    pub fn release(&self) -> &str {
        match self {
            UpgradeMark::Pending(v)
            | UpgradeMark::Handover(v)
            | UpgradeMark::Rollback(v)
            | UpgradeMark::Promoted(v) => v,
        }
    }

    /// The mark's prefix.
    pub fn prefix(&self) -> &'static str {
        match self {
            UpgradeMark::Pending(_) => PENDING,
            UpgradeMark::Handover(_) => HANDOVER,
            UpgradeMark::Rollback(_) => ROLLBACK,
            UpgradeMark::Promoted(_) => PROMOTED,
        }
    }
}

impl fmt::Display for UpgradeMark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.prefix(), self.release())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// REVIEW28 P2-9: the strings are `<prefix><release>`, and every mark parses back to itself.
    #[test]
    fn p2_9_every_mark_round_trips_through_its_string() {
        for mark in [
            UpgradeMark::Pending("v2".into()),
            UpgradeMark::Handover("v2.0.1-rc.1".into()),
            UpgradeMark::Rollback("v1".into()),
            UpgradeMark::Promoted("0.1.0".into()),
        ] {
            let text = mark.to_string();
            assert!(text.starts_with(mark.prefix()), "{text}");
            assert_eq!(UpgradeMark::parse(&text), Some(mark.clone()), "{text}");
            assert_eq!(text, format!("{}{}", mark.prefix(), mark.release()));
        }
        assert_eq!(UpgradeMark::Pending("v2".into()).to_string(), "pending:v2");
        assert_eq!(
            UpgradeMark::Handover("v2".into()).to_string(),
            "handover:v2"
        );
        assert_eq!(
            UpgradeMark::Rollback("v2".into()).to_string(),
            "rollback:v2"
        );
        assert_eq!(
            UpgradeMark::Promoted("v2".into()).to_string(),
            "promoted:v2"
        );
    }

    #[test]
    fn p2_9_a_text_that_is_no_mark_parses_to_none() {
        for text in [
            "",
            "pending",
            "rollback",
            "pending v2",
            "Pending:v2",
            "unknown:v2",
            "v2",
        ] {
            assert_eq!(UpgradeMark::parse(text), None, "{text:?}");
        }
        // a release may hold the separator
        assert_eq!(
            UpgradeMark::parse("rollback:v2:b"),
            Some(UpgradeMark::Rollback("v2:b".into()))
        );
        assert_eq!(
            UpgradeMark::parse("pending:"),
            Some(UpgradeMark::Pending(String::new()))
        );
    }

    /// The watcher's crash query is built from the rollback prefix, not a second copy of it.
    #[test]
    fn p2_9_the_crash_query_names_the_rollback_prefix() {
        let sql = crate::watcher::crashes_sql();
        assert!(
            sql.contains(&format!("upgrade = '{ROLLBACK}' || release")),
            "{sql}"
        );
        assert!(
            sql.contains("node_boot") && sql.contains("group by node_id"),
            "{sql}"
        );
    }
}
