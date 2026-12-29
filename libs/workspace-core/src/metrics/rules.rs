//! The rules that ship with the app. One static table; [`default_rules`] turns it into rules. The
//! words of each are `azworkspace-alert-<id>` (and a name `azworkspace-alert-<id>-name` for the
//! list of rules).
//!
//! Rules of one group tell the same thing at two limits: the worse one has the line. The limits are the ones a person would pick for a small
//! company's server; each can be changed or turned off on the page of the alerts.

use azlin_metrics::Filter;

use crate::{
    checks::Fix,
    metrics::{
        alerts::{Rule, Severity, Tell},
        condition::{Condition, Fault, Scope},
        num::Num,
    },
};

/// A condition as the table holds it (a [`Num`] is not made in a `static`).
#[derive(Clone, Copy)]
pub enum Asks {
    Over(f64),
    Under(f64),
    Rises { by: f64, within: u64 },
    Fault(Fault),
}

impl Asks {
    fn condition(self) -> Condition {
        match self {
            Asks::Over(limit) => Condition::Over(Num::of(limit)),
            Asks::Under(limit) => Condition::Under(Num::of(limit)),
            Asks::Rises { by, within } => Condition::Rises { by: Num::of(by), within },
            Asks::Fault(fault) => Condition::Fault(fault),
        }
    }
}

/// A rule as the table holds it.
pub struct RuleDef {
    pub id: &'static str,
    pub metric: &'static str,
    /// Labels the series must have, as `(name, value)`.
    pub eq: &'static [(&'static str, &'static str)],
    pub when: Asks,
    pub for_seconds: u64,
    pub severity: Severity,
    pub fix: Option<Fix>,
    pub group: Option<&'static str>,
}

const MIN: u64 = 60;
const HOUR: u64 = 3600;

const fn def(id: &'static str, metric: &'static str, when: Asks, for_seconds: u64, severity: Severity) -> RuleDef {
    RuleDef { id, metric, eq: &[], when, for_seconds, severity, fix: None, group: None }
}

/// The shipped rules.
pub static DEFAULTS: [RuleDef; 27] = [
    RuleDef { group: Some("server-down"), ..def("server-down", "server.reach.down", Asks::Fault(Fault::Broken), 5 * MIN, Severity::Critical) },
    RuleDef { group: Some("disk"), ..def("disk-85", "server.disk.used.pct", Asks::Over(85.0), 10 * MIN, Severity::Warning) },
    RuleDef { group: Some("disk"), ..def("disk-95", "server.disk.used.pct", Asks::Over(95.0), 5 * MIN, Severity::Critical) },
    RuleDef { group: Some("inodes"), ..def("inodes-90", "server.disk.inodes.pct", Asks::Over(90.0), 10 * MIN, Severity::Warning) },
    RuleDef { group: Some("memory"), ..def("mem-90", "server.mem.used.pct", Asks::Over(90.0), 15 * MIN, Severity::Warning) },
    RuleDef { group: Some("cpu"), ..def("cpu-90", "server.cpu.pct", Asks::Over(90.0), 15 * MIN, Severity::Warning) },
    RuleDef { fix: Some(Fix::RestartService), group: Some("unit"), ..def("unit-failed", "server.unit.failed", Asks::Fault(Fault::Broken), 3 * MIN, Severity::Critical) },
    RuleDef { group: Some("reboot"), ..def("reboot-needed", "server.reboot.needed", Asks::Fault(Fault::Any), 24 * HOUR, Severity::Note) },
    RuleDef { fix: Some(Fix::GetCertificate), group: Some("cert"), ..def("cert-14", "mail.cert.days", Asks::Under(14.0), 0, Severity::Warning) },
    RuleDef { fix: Some(Fix::GetCertificate), group: Some("cert"), ..def("cert-3", "mail.cert.days", Asks::Under(3.0), 0, Severity::Critical) },
    RuleDef { group: Some("queue"), ..def("queue-growing", "mail.queue.length", Asks::Rises { by: 10.0, within: 30 * MIN }, 10 * MIN, Severity::Warning) },
    RuleDef { eq: &[("from", "server")], fix: Some(Fix::OpenPorts), group: Some("port"), ..def("port-closed-server", "mail.port.closed", Asks::Fault(Fault::Any), 5 * MIN, Severity::Critical) },
    RuleDef { eq: &[("from", "app")], group: Some("port"), ..def("port-closed-app", "mail.port.closed", Asks::Fault(Fault::Any), 15 * MIN, Severity::Note) },
    RuleDef { group: Some("sync-lag"), ..def("sync-lag-1h", "drive.unsynced.oldest.seconds", Asks::Over(3600.0), 10 * MIN, Severity::Warning) },
    RuleDef { group: Some("sync-lag"), ..def("sync-lag-1d", "drive.unsynced.oldest.seconds", Asks::Over(86_400.0), 10 * MIN, Severity::Critical) },
    RuleDef { group: Some("storage-link"), ..def("storage-waiting", "drive.storage.down", Asks::Fault(Fault::Any), 10 * MIN, Severity::Warning) },
    RuleDef { group: Some("storage-link"), ..def("storage-down", "drive.storage.down", Asks::Fault(Fault::Broken), 10 * MIN, Severity::Critical) },
    RuleDef { group: Some("failed-files"), ..def("failed-files", "drive.failed.files", Asks::Over(0.0), 30 * MIN, Severity::Warning) },
    RuleDef { fix: Some(Fix::AddDnsRecords), group: Some("drift"), ..def("drift", "mail.dns.drift", Asks::Fault(Fault::Any), 10 * MIN, Severity::Warning) },
    RuleDef { fix: Some(Fix::AddDnsRecords), group: Some("drift"), ..def("drift-required", "mail.dns.drift", Asks::Fault(Fault::Broken), 10 * MIN, Severity::Critical) },
    RuleDef { group: Some("expiry"), ..def("domain-expiry-30", "domain.expiry.days", Asks::Under(30.0), 0, Severity::Note) },
    RuleDef { group: Some("expiry"), ..def("domain-expiry-7", "domain.expiry.days", Asks::Under(7.0), 0, Severity::Critical) },
    RuleDef { group: Some("pages"), ..def("pages-down", "pages.down", Asks::Fault(Fault::Any), 5 * MIN, Severity::Critical) },
    RuleDef { group: Some("runner"), ..def("runner-offline", "runner.offline", Asks::Fault(Fault::Any), 10 * MIN, Severity::Warning) },
    // at once: the watch has waited already
    RuleDef { group: Some("watch"), ..def("server-changed", "watch.alert", Asks::Fault(Fault::Any), 0, Severity::Warning) },
    RuleDef { group: Some("watch"), ..def("break-in", "watch.alert", Asks::Fault(Fault::Broken), 0, Severity::Critical) },
    RuleDef { group: Some("watch-silent"), ..def("watch-silent", "watch.silent", Asks::Fault(Fault::Any), 0, Severity::Critical) },
];

/// The shipped rule `id`, as it ships.
#[must_use]
pub fn shipped(id: &str) -> Option<Rule> {
    default_rules().into_iter().find(|rule| rule.id == id)
}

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
            when: d.when.condition(),
            for_seconds: d.for_seconds,
            scope: Scope::All,
            severity: d.severity,
            tell: Tell::Device,
            fix: d.fix,
            group: d.group.map(str::to_string),
            enabled: true,
        })
        .collect()
}
