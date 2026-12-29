//! What a rule asks: its condition, what it is about (a server, a domain, a website), and for which of them it holds.
//!
//! A [`Condition`] is one of four sentences: over a number, under a number, rising by a number in a time, or a fault. There is no operator to
//! put beside a number: a state (`server.reach.down`) has a [`Fault`], and nobody reads "reachability at least 2". The words are in the app
//! (`ws_alert_words`), one sentence for each.

use azlin_metrics::{store::Point, Key, Kind, Time};
use serde::{Deserialize, Serialize};

use crate::metrics::num::Num;

/// How bad the state of a metric has to be. A state is 0 (fine), 1 (wrong, or not as it should be) or 2 (broken).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Fault {
    /// 1 or 2.
    Any,
    /// 2.
    Broken,
}

impl Fault {
    /// The least value that is this fault.
    #[must_use]
    pub const fn least(self) -> f64 {
        match self {
            Fault::Any => 1.0,
            Fault::Broken => 2.0,
        }
    }
}

/// When a rule holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Condition {
    /// The value is over the number.
    Over(Num),
    /// The value is under the number.
    Under(Num),
    /// The value is more than `by` higher than it was `within` seconds earlier.
    Rises { by: Num, within: u64 },
    /// The state is at least this bad.
    Fault(Fault),
}

impl Condition {
    /// Whether a value holds; for [`Condition::Rises`] the value `within` seconds earlier has to be known.
    #[must_use]
    pub fn holds(self, value: f64, earlier: Option<f64>) -> bool {
        match self {
            Condition::Over(limit) => value > limit.get(),
            Condition::Under(limit) => value < limit.get(),
            Condition::Rises { by, within: _ } => earlier.is_some_and(|before| value - before > by.get()),
            Condition::Fault(fault) => value >= fault.least(),
        }
    }

    /// Whether the condition holds at the point `at` of a series.
    pub(super) fn holds_at(self, points: &[Point], at: usize) -> bool {
        let earlier = match self {
            Condition::Rises { by: _, within } => {
                let before = points[at].t.saturating_sub(within);
                let known = points[..=at].partition_point(|p| p.t <= before);
                known.checked_sub(1).map(|i| points[i].v)
            }
            Condition::Over(_) | Condition::Under(_) | Condition::Fault(_) => None,
        };
        self.holds(points[at].v, earlier)
    }

    /// How far back the condition looks, in seconds.
    #[must_use]
    pub const fn looks_back(self) -> Time {
        match self {
            Condition::Rises { by: _, within } => within,
            Condition::Over(_) | Condition::Under(_) | Condition::Fault(_) => 0,
        }
    }

    /// The number of the condition. A fault has none.
    #[must_use]
    pub const fn limit(self) -> Option<Num> {
        match self {
            Condition::Over(limit) | Condition::Under(limit) | Condition::Rises { by: limit, within: _ } => Some(limit),
            Condition::Fault(_) => None,
        }
    }
}

/// What a metric is about, and so what its rule is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Subject {
    Server,
    /// The mail on a server.
    Mail,
    Domain,
    Website,
    /// A machine that builds and tests.
    Runner,
    /// The storage account. This app cannot read one yet.
    /// A server of a network that is watched for break-ins, by its name in the network.
    Watched,
    Storage,
    /// How many people, servers and domains there are.
    Workspace,
}

impl Subject {
    /// What the metric `name` is about.
    #[must_use]
    pub fn of(name: &str) -> Subject {
        // the DNS records of the mail are those of a domain
        if name == "mail.dns.drift" {
            return Subject::Domain;
        }
        match name.split('.').next().unwrap_or("") {
            "server" => Subject::Server,
            "mail" | "drive" => Subject::Mail,
            "domain" => Subject::Domain,
            "pages" => Subject::Website,
            "runner" => Subject::Runner,
            "watch" => Subject::Watched,
            "storage" => Subject::Storage,
            _ => Subject::Workspace,
        }
    }

    /// The label that names one of them.
    #[must_use]
    pub const fn label(self) -> Option<&'static str> {
        match self {
            Subject::Server | Subject::Mail => Some("server"),
            Subject::Domain => Some("domain"),
            Subject::Website => Some("page"),
            Subject::Runner => Some("runner"),
            Subject::Watched => Some("member"),
            Subject::Storage | Subject::Workspace => None,
        }
    }
}

/// For which servers (domains, websites, runners) a rule holds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    /// Every one, also one that is added later.
    #[default]
    All,
    /// These, by the value of their label (a server by its id).
    Only(Vec<String>),
}

impl Scope {
    /// Whether the scope of a rule about `metric` holds the series `key`.
    #[must_use]
    pub fn holds(&self, metric: &str, key: &Key) -> bool {
        match self {
            Scope::All => true,
            Scope::Only(names) => Subject::of(metric).label().and_then(|label| key.label(label)).is_some_and(|value| names.iter().any(|name| name == value)),
        }
    }
}

/// Which faults a metric can have. Most states know one; the choice between two is offered only where both exist. Empty: the metric is no state.
#[must_use]
pub fn faults_of(name: &str) -> &'static [Fault] {
    match azlin_metrics::model::info(name) {
        Some(info) if info.kind == Kind::State => match name {
            "mail.dns.drift" | "domain.records.drift" | "drive.storage.down" | "watch.alert" => &[Fault::Any, Fault::Broken],
            // 1 is a service on its way up, or an answer that could not be read
            "server.unit.failed" | "server.reach.down" => &[Fault::Broken],
            _ => &[Fault::Any],
        },
        _ => &[],
    }
}

#[cfg(test)]
#[path = "condition_test.rs"]
mod condition_test;
