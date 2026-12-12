//! The rules that ship with the app. One static table; [`default_rules`] turns it into rules. The
//! words of each are `azworkspace-alert-<id>` (and a name `azworkspace-alert-<id>-name` for the
//! list of rules).
//!
//! Where the value of a metric is a state (0 fine, 1 look at it, 2 broken), a rule for 1 and a rule
//! for 2 of the same group tell the worst. The limits are the ones a person would pick for a small
//! company's server; each can be turned off in the Alerts tab.

use azlin_metrics::Filter;

use crate::{
    checks::Fix,
    metrics::{
        alerts::{Op, Rule, Severity},
        num::Num,
    },
};

/// A rule as the table holds it.
pub struct RuleDef {
    pub id: &'static str,
    pub metric: &'static str,
    /// Labels the series must have, as `(name, value)`.
    pub eq: &'static [(&'static str, &'static str)],
    pub op: Op,
    pub value: f64,
    pub window: u64,
    pub for_seconds: u64,
    pub severity: Severity,
    pub fix: Option<Fix>,
    pub group: Option<&'static str>,
}

const MIN: u64 = 60;
const HOUR: u64 = 3600;

const fn def(id: &'static str, metric: &'static str, op: Op, value: f64, for_seconds: u64, severity: Severity) -> RuleDef {
    RuleDef { id, metric, eq: &[], op, value, window: 0, for_seconds, severity, fix: None, group: None }
}

/// The shipped rules.
pub static DEFAULTS: [RuleDef; 24] = [
    RuleDef { group: Some("server-down"), ..def("server-down", "server.reach.down", Op::Ge, 2.0, 5 * MIN, Severity::Broken) },
    RuleDef { group: Some("disk"), ..def("disk-85", "server.disk.used.pct", Op::Gt, 85.0, 10 * MIN, Severity::Look) },
    RuleDef { group: Some("disk"), ..def("disk-95", "server.disk.used.pct", Op::Gt, 95.0, 5 * MIN, Severity::Broken) },
    RuleDef { group: Some("inodes"), ..def("inodes-90", "server.disk.inodes.pct", Op::Gt, 90.0, 10 * MIN, Severity::Look) },
    RuleDef { group: Some("memory"), ..def("mem-90", "server.mem.used.pct", Op::Gt, 90.0, 15 * MIN, Severity::Look) },
    RuleDef { group: Some("cpu"), ..def("cpu-90", "server.cpu.pct", Op::Gt, 90.0, 15 * MIN, Severity::Look) },
    RuleDef { fix: Some(Fix::RestartService), group: Some("unit"), ..def("unit-failed", "server.unit.failed", Op::Ge, 2.0, 3 * MIN, Severity::Broken) },
    RuleDef { group: Some("reboot"), ..def("reboot-needed", "server.reboot.needed", Op::Ge, 1.0, 24 * HOUR, Severity::Look) },
    RuleDef { fix: Some(Fix::GetCertificate), group: Some("cert"), ..def("cert-14", "mail.cert.days", Op::Lt, 14.0, 0, Severity::Look) },
    RuleDef { fix: Some(Fix::GetCertificate), group: Some("cert"), ..def("cert-3", "mail.cert.days", Op::Lt, 3.0, 0, Severity::Broken) },
    RuleDef { window: 30 * MIN, group: Some("queue"), ..def("queue-growing", "mail.queue.length", Op::RisesBy, 10.0, 10 * MIN, Severity::Look) },
    RuleDef { eq: &[("from", "server")], fix: Some(Fix::OpenPorts), group: Some("port"), ..def("port-closed-server", "mail.port.closed", Op::Ge, 1.0, 5 * MIN, Severity::Broken) },
    RuleDef { eq: &[("from", "app")], group: Some("port-app"), ..def("port-closed-app", "mail.port.closed", Op::Ge, 1.0, 15 * MIN, Severity::Look) },
    RuleDef { group: Some("sync-lag"), ..def("sync-lag-1h", "drive.unsynced.oldest.seconds", Op::Gt, 3600.0, 10 * MIN, Severity::Look) },
    RuleDef { group: Some("sync-lag"), ..def("sync-lag-1d", "drive.unsynced.oldest.seconds", Op::Gt, 86_400.0, 10 * MIN, Severity::Broken) },
    RuleDef { group: Some("storage-link"), ..def("storage-waiting", "drive.storage.down", Op::Ge, 1.0, 10 * MIN, Severity::Look) },
    RuleDef { group: Some("storage-link"), ..def("storage-down", "drive.storage.down", Op::Ge, 2.0, 10 * MIN, Severity::Broken) },
    RuleDef { group: Some("failed-files"), ..def("failed-files", "drive.failed.files", Op::Gt, 0.0, 30 * MIN, Severity::Look) },
    RuleDef { fix: Some(Fix::AddDnsRecords), group: Some("drift"), ..def("drift", "mail.dns.drift", Op::Ge, 1.0, 10 * MIN, Severity::Look) },
    RuleDef { fix: Some(Fix::AddDnsRecords), group: Some("drift"), ..def("drift-required", "mail.dns.drift", Op::Ge, 2.0, 10 * MIN, Severity::Broken) },
    RuleDef { group: Some("expiry"), ..def("domain-expiry-30", "domain.expiry.days", Op::Lt, 30.0, 0, Severity::Look) },
    RuleDef { group: Some("expiry"), ..def("domain-expiry-7", "domain.expiry.days", Op::Lt, 7.0, 0, Severity::Broken) },
    RuleDef { group: Some("pages"), ..def("pages-down", "pages.down", Op::Ge, 1.0, 5 * MIN, Severity::Broken) },
    RuleDef { group: Some("runner"), ..def("runner-offline", "runner.offline", Op::Ge, 1.0, 10 * MIN, Severity::Look) },
];

/// The shipped rules as rules.
#[must_use]
pub fn default_rules() -> Vec<Rule> {
    DEFAULTS
        .iter()
        .map(|d| Rule {
            id: d.id.to_string(),
            name: None,
            metric: d.metric.to_string(),
            filters: d.eq.iter().map(|(k, v)| Filter::Eq((*k).to_string(), (*v).to_string())).collect(),
            op: d.op,
            value: Num::of(d.value),
            window: d.window,
            for_seconds: d.for_seconds,
            severity: d.severity,
            fix: d.fix,
            group: d.group.map(str::to_string),
            enabled: true,
        })
        .collect()
}
