//! The runbooks as checklists: what to do in each situation, step by step, each step naming the
//! page (and sub-page) it is done on. The Runbooks page lists them; the one picked keeps its steps
//! in a column beside every page until it is closed, so the operator works down the list without
//! leaving AzCtl. The words are keys of the resources (`azctl-rb-<name>...`).

use crate::pages::{place, Page};

/// One step: its words (a key) and the page it is done on, when AzCtl has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub words: &'static str,
    pub go: Option<(Page, usize)>,
}

/// A runbook: its id (the scripts and the ids use it), its title and when to use it (keys), and
/// its steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Runbook {
    pub name: &'static str,
    pub title: &'static str,
    pub when: &'static str,
    pub steps: &'static [Step],
}

const fn step(words: &'static str, go: Option<(Page, usize)>) -> Step {
    Step { words, go }
}

const fn book(name: &'static str, title: &'static str, when: &'static str, steps: &'static [Step]) -> Runbook {
    Runbook { name, title, when, steps }
}

/// Every runbook, in the order of the list: the daily round first, then what can happen, then
/// the money and legal side, then the proofs.
pub const ALL: &[Runbook] = &[
    book("daily", "azctl-rb-daily", "azctl-rb-daily-when", &[
        step("azctl-rb-daily-1", Some((Page::Health, 0))),
        step("azctl-rb-daily-2", Some((Page::Alerts, 0))),
        step("azctl-rb-daily-3", Some((Page::Health, 0))),
        step("azctl-rb-daily-4", Some((Page::Servers, place::SERVERS_DISKS))),
        step("azctl-rb-daily-5", Some((Page::Logs, place::LOGS_EVENTS))),
        step("azctl-rb-daily-6", Some((Page::Prices, place::PRICES_LADDER))),
    ]),
    book("alert", "azctl-rb-alert", "azctl-rb-alert-when", &[
        step("azctl-rb-alert-1", Some((Page::Alerts, 0))),
        step("azctl-rb-alert-2", Some((Page::Health, 0))),
        step("azctl-rb-alert-3", Some((Page::Health, 0))),
        step("azctl-rb-alert-4", Some((Page::Alerts, 0))),
    ]),
    book("disk-dies", "azctl-rb-disk-dies", "azctl-rb-disk-dies-when", &[
        step("azctl-rb-disk-dies-1", Some((Page::Servers, place::SERVERS_DISKS))),
        step("azctl-rb-disk-dies-2", Some((Page::Health, 0))),
        step("azctl-rb-disk-dies-3", Some((Page::Servers, place::SERVERS_DISKS))),
        step("azctl-rb-disk-dies-4", Some((Page::Servers, place::SERVERS_ADD))),
        step("azctl-rb-disk-dies-5", Some((Page::Servers, place::SERVERS_MAP))),
    ]),
    book("drain", "azctl-rb-drain", "azctl-rb-drain-when", &[
        step("azctl-rb-drain-1", Some((Page::Servers, place::SERVERS_MAP))),
        step("azctl-rb-drain-2", Some((Page::Servers, place::SERVERS_MAP))),
        step("azctl-rb-drain-3", Some((Page::Servers, place::SERVERS_DISKS))),
        step("azctl-rb-drain-4", Some((Page::Servers, place::SERVERS_DISKS))),
        step("azctl-rb-drain-5", Some((Page::Servers, place::SERVERS_MAP))),
    ]),
    book("replace-disk", "azctl-rb-replace-disk", "azctl-rb-replace-disk-when", &[
        step("azctl-rb-replace-disk-1", Some((Page::Servers, place::SERVERS_DISKS))),
        step("azctl-rb-replace-disk-2", Some((Page::Servers, place::SERVERS_DISKS))),
        step("azctl-rb-replace-disk-3", Some((Page::Servers, place::SERVERS_ADD))),
        step("azctl-rb-replace-disk-4", Some((Page::Servers, place::SERVERS_MAP))),
    ]),
    book("fill-bays", "azctl-rb-fill-bays", "azctl-rb-fill-bays-when", &[
        step("azctl-rb-fill-bays-1", None),
        step("azctl-rb-fill-bays-2", Some((Page::Servers, place::SERVERS_ADD))),
        step("azctl-rb-fill-bays-3", Some((Page::Servers, place::SERVERS_DISKS))),
        step("azctl-rb-fill-bays-4", Some((Page::Servers, place::SERVERS_MAP))),
    ]),
    book("repair", "azctl-rb-repair", "azctl-rb-repair-when", &[
        step("azctl-rb-repair-1", Some((Page::Health, 0))),
        step("azctl-rb-repair-2", Some((Page::Health, 0))),
        step("azctl-rb-repair-3", Some((Page::Health, 0))),
        step("azctl-rb-repair-4", Some((Page::Health, 0))),
    ]),
    book("keys", "azctl-rb-keys", "azctl-rb-keys-when", &[
        step("azctl-rb-keys-1", Some((Page::Keys, place::KEYS_KEYS))),
        step("azctl-rb-keys-2", Some((Page::Keys, place::KEYS_KEYS))),
        step("azctl-rb-keys-3", Some((Page::Keys, place::KEYS_KEYS))),
        step("azctl-rb-keys-4", Some((Page::Keys, place::KEYS_KEYS))),
        step("azctl-rb-keys-5", Some((Page::Keys, place::KEYS_CERTS))),
        step("azctl-rb-keys-6", Some((Page::Keys, place::KEYS_TOKENS))),
    ]),
    book("releases", "azctl-rb-releases", "azctl-rb-releases-when", &[
        step("azctl-rb-releases-1", Some((Page::Releases, 0))),
        step("azctl-rb-releases-2", Some((Page::Releases, 0))),
        step("azctl-rb-releases-3", Some((Page::Releases, 0))),
        step("azctl-rb-releases-4", Some((Page::Releases, 0))),
    ]),
    book("worker-wrong", "azctl-rb-worker-wrong", "azctl-rb-worker-wrong-when", &[
        step("azctl-rb-worker-wrong-1", Some((Page::Setup, place::SETUP_CLOUD))),
        step("azctl-rb-worker-wrong-2", None),
        step("azctl-rb-worker-wrong-3", Some((Page::Setup, place::SETUP_CLOUD))),
        step("azctl-rb-worker-wrong-4", None),
        step("azctl-rb-worker-wrong-5", Some((Page::Health, 0))),
    ]),
    book("lost-server", "azctl-rb-lost-server", "azctl-rb-lost-server-when", &[
        step("azctl-rb-lost-server-1", Some((Page::Servers, place::SERVERS_ADD))),
        step("azctl-rb-lost-server-2", None),
        step("azctl-rb-lost-server-3", Some((Page::Health, 0))),
        step("azctl-rb-lost-server-4", Some((Page::Disks, place::DISKS_LOCATE))),
    ]),
    book("grow", "azctl-rb-grow", "azctl-rb-grow-when", &[
        step("azctl-rb-grow-1", Some((Page::Capacity, place::CAPACITY_GROWTH))),
        step("azctl-rb-grow-2", Some((Page::Servers, place::SERVERS_ADD))),
        step("azctl-rb-grow-3", None),
        step("azctl-rb-grow-4", Some((Page::Servers, place::SERVERS_MAP))),
        step("azctl-rb-grow-5", Some((Page::Servers, place::SERVERS_MAP))),
    ]),
    book("offsite", "azctl-rb-offsite", "azctl-rb-offsite-when", &[
        step("azctl-rb-offsite-1", Some((Page::Health, 0))),
        step("azctl-rb-offsite-2", Some((Page::Capacity, place::CAPACITY_BUCKETS))),
        step("azctl-rb-offsite-3", Some((Page::Logs, place::LOGS_NODE))),
        step("azctl-rb-offsite-4", Some((Page::Setup, place::SETUP_BACKUPS))),
    ]),
    book("turso-down", "azctl-rb-turso-down", "azctl-rb-turso-down-when", &[
        step("azctl-rb-turso-down-1", None),
        step("azctl-rb-turso-down-2", Some((Page::Health, 0))),
        step("azctl-rb-turso-down-3", Some((Page::Connections, 0))),
    ]),
    book("turso-lost", "azctl-rb-turso-lost", "azctl-rb-turso-lost-when", &[
        step("azctl-rb-turso-lost-1", None),
        step("azctl-rb-turso-lost-2", Some((Page::Setup, place::SETUP_BACKUPS))),
        step("azctl-rb-turso-lost-3", Some((Page::Setup, place::SETUP_CONTROL))),
        step("azctl-rb-turso-lost-4", None),
        step("azctl-rb-turso-lost-5", Some((Page::Setup, place::SETUP_TABLES))),
        step("azctl-rb-turso-lost-6", Some((Page::Setup, place::SETUP_CLOUD))),
        step("azctl-rb-turso-lost-7", Some((Page::Keys, place::KEYS_TOKENS))),
        step("azctl-rb-turso-lost-8", Some((Page::Keys, place::KEYS_KEYS))),
        step("azctl-rb-turso-lost-9", Some((Page::Customers, place::CUSTOMERS_PAYMENTS))),
    ]),
    book("cloudflare-down", "azctl-rb-cloudflare-down", "azctl-rb-cloudflare-down-when", &[
        step("azctl-rb-cloudflare-down-1", Some((Page::Network, place::NETWORK_CHECKS))),
        step("azctl-rb-cloudflare-down-2", Some((Page::Keys, place::KEYS_CERTS))),
        step("azctl-rb-cloudflare-down-3", None),
    ]),
    book("reports", "azctl-rb-reports", "azctl-rb-reports-when", &[
        step("azctl-rb-reports-1", Some((Page::Customers, place::CUSTOMERS_REPORTS))),
        step("azctl-rb-reports-2", Some((Page::Customers, place::CUSTOMERS_REPORTS))),
        step("azctl-rb-reports-3", Some((Page::Customers, place::CUSTOMERS_LINKS))),
    ]),
    book("hacked", "azctl-rb-hacked", "azctl-rb-hacked-when", &[
        step("azctl-rb-hacked-1", Some((Page::Customers, place::CUSTOMERS_INCIDENTS))),
        step("azctl-rb-hacked-2", Some((Page::Customers, place::CUSTOMERS_INCIDENTS))),
        step("azctl-rb-hacked-3", Some((Page::Customers, place::CUSTOMERS_BANS))),
    ]),
    book("chargebacks", "azctl-rb-chargebacks", "azctl-rb-chargebacks-when", &[
        step("azctl-rb-chargebacks-1", Some((Page::Customers, place::CUSTOMERS_PAYMENTS))),
        step("azctl-rb-chargebacks-2", Some((Page::Customers, place::CUSTOMERS_PAYMENTS))),
        step("azctl-rb-chargebacks-3", Some((Page::Customers, place::CUSTOMERS_PAYMENTS))),
    ]),
    book("authority", "azctl-rb-authority", "azctl-rb-authority-when", &[
        step("azctl-rb-authority-1", Some((Page::Customers, place::CUSTOMERS_AUTHORITY))),
        step("azctl-rb-authority-2", Some((Page::Customers, place::CUSTOMERS_AUTHORITY))),
        step("azctl-rb-authority-3", Some((Page::Customers, place::CUSTOMERS_AUTHORITY))),
    ]),
    book("release-image", "azctl-rb-release-image", "azctl-rb-release-image-when", &[
        step("azctl-rb-release-image-1", None),
        step("azctl-rb-release-image-2", Some((Page::Images, place::IMAGES_IMAGES))),
        step("azctl-rb-release-image-3", Some((Page::Images, place::IMAGES_IMAGES))),
        step("azctl-rb-release-image-4", Some((Page::Images, place::IMAGES_IMAGES))),
        step("azctl-rb-release-image-5", Some((Page::Images, place::IMAGES_IMAGES))),
        step("azctl-rb-release-image-6", Some((Page::Images, place::IMAGES_IMAGES))),
        step("azctl-rb-release-image-7", Some((Page::Releases, 0))),
        step("azctl-rb-release-image-8", Some((Page::Images, place::IMAGES_IMAGES))),
    ]),
    book("prove", "azctl-rb-prove", "azctl-rb-prove-when", &[
        step("azctl-rb-prove-1", Some((Page::SelfTest, 0))),
        step("azctl-rb-prove-2", Some((Page::Disks, place::DISKS_LOCATE))),
        step("azctl-rb-prove-3", Some((Page::Disks, place::DISKS_LOCATE))),
        step("azctl-rb-prove-4", Some((Page::Disks, place::DISKS_DISKS))),
        step("azctl-rb-prove-5", Some((Page::Servers, place::SERVERS_MAP))),
    ]),
];

/// The runbook named `name`.
#[must_use]
pub fn find(name: &str) -> Option<(usize, &'static Runbook)> {
    ALL.iter().enumerate().find(|(_, r)| r.name == name)
}

#[cfg(test)]
#[path = "tests/runbooks_tests.rs"]
mod tests;
