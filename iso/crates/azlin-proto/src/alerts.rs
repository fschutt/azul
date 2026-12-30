//! Alerts: the watcher's rules over the control tables, and the notices it sends about them.
//!
//! A notice says that something needs a look and where: a node or block id, the class of problem
//! in plain words, and "open AzCtl". Its text comes from [`RULES`], one fixed English entry per
//! [`Class`]. Only the ids go into it, never a name, an address, an error string of the system or
//! anything a customer stored. The details stay in Turso, where AzCtl reads them with the
//! operator's own credentials.
//!
//! Every watcher run takes the same steps, written here as pure functions so the Worker,
//! `azctl watch` and the tests share them. The control tables become [`Facts`]. [`advance_marks`]
//! compares two counters with the last run's. [`evaluate`] lists the [`Alert`]s that hold now.
//! [`reconcile`] opens, clears and resolves the page rows. [`due_notices_with`] picks what to send
//! after the silences (and mutes), the dedup windows and the rate limit.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::units::Secs;

use crate::nodesig::VerifiedBoot;
use crate::paging::{self, BlockHealth, NodeHealth, HEARTBEAT_DOWN_SECS};
use crate::upgrade_mark::UpgradeMark;

/// How soon someone should look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Data or service is at risk now: look at once.
    Critical,
    /// Something is broken or will break soon: look today.
    Warning,
    /// Worth knowing; nothing breaks yet.
    Notice,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Critical => "critical",
            Severity::Warning => "warning",
            Severity::Notice => "notice",
        }
    }

    /// The severity a word names (the stored `pages.severity`, a silence's `severity=` matcher); none for any other
    /// text. The one parser of the three words (X-DELTA-NODE8-7).
    #[must_use]
    pub fn from_text(text: &str) -> Option<Severity> {
        [Severity::Critical, Severity::Warning, Severity::Notice]
            .into_iter()
            .find(|s| s.as_str() == text)
    }
}

/// What an alert of a class is about, and so what its key names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubjectKind {
    Node,
    Block,
    /// The control plane as a whole (the token server, the watcher).
    None,
}

/// Every kind of problem the watcher notices. [`RULES`] holds one entry per class, in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Class {
    BlockDown,
    BlockSecondFault,
    NodeDown,
    UpgradeStuck,
    UpgradeRolledBack,
    CrashLoopRollback,
    BootStuck,
    TimeSync,
    Firewall,
    DnsFallback,
    DnsStale,
    CertExpiring,
    CertExpired,
    NodeCertExpiring,
    CertRenewalFailing,
    DcLoss,
    RepairStuck,
    ChunksLost,
    PgAtRisk,
    MapRefused,
    DiskFailed,
    DiskAttention,
    DisksServerWide,
    MetaCorrupt,
    OffsiteLag,
    OffsiteMissing,
    OffsiteGap,
    ControlStale,
    TokenServerErrors,
    TokenServerStalled,
    NodeTokenEnding,
    TokenServerTokenEnding,
    WatcherTokenEnding,
    SecretsEnding,
    LogsDropped,
    CapacityGrowth,
    TierFill,
    TierClosed,
    PaymentReversal,
    Test,
    More,
    DailyReport,
    CanaryFailed,
    CanaryStalled,
    CertUnknown,
    BackupStale,
    TlsPin,
    MetaDiskFull,
    OperatorCredential,
    MoveSweepPending,
    MoveFrozen,
    DisksMissing,
    S3Errors,
    S3Latency,
    EndpointUnreachable,
    TokenServerUnreachable,
    OffsiteUnreadable,
    OffsitePurgeBurst,
    LatePayment,
    SchemaBehind,
    OffsiteSnapshotStale,
    RestoreAltered,
    RestoreUnreported,
    MemoryUnread,
    OperatorOrders,
}

impl Class {
    /// Every class, in the order of [`RULES`].
    pub const ALL: [Class; 65] = [
        Class::BlockDown,
        Class::BlockSecondFault,
        Class::NodeDown,
        Class::UpgradeStuck,
        Class::UpgradeRolledBack,
        Class::CrashLoopRollback,
        Class::BootStuck,
        Class::TimeSync,
        Class::Firewall,
        Class::DnsFallback,
        Class::DnsStale,
        Class::CertExpiring,
        Class::CertExpired,
        Class::NodeCertExpiring,
        Class::CertRenewalFailing,
        Class::DcLoss,
        Class::RepairStuck,
        Class::ChunksLost,
        Class::PgAtRisk,
        Class::MapRefused,
        Class::DiskFailed,
        Class::DiskAttention,
        Class::DisksServerWide,
        Class::MetaCorrupt,
        Class::OffsiteLag,
        Class::OffsiteMissing,
        Class::OffsiteGap,
        Class::ControlStale,
        Class::TokenServerErrors,
        Class::TokenServerStalled,
        Class::NodeTokenEnding,
        Class::TokenServerTokenEnding,
        Class::WatcherTokenEnding,
        Class::SecretsEnding,
        Class::LogsDropped,
        Class::CapacityGrowth,
        Class::TierFill,
        Class::TierClosed,
        Class::PaymentReversal,
        Class::Test,
        Class::More,
        Class::DailyReport,
        Class::CanaryFailed,
        Class::CanaryStalled,
        Class::CertUnknown,
        Class::BackupStale,
        Class::TlsPin,
        Class::MetaDiskFull,
        Class::OperatorCredential,
        Class::MoveSweepPending,
        Class::MoveFrozen,
        Class::DisksMissing,
        Class::S3Errors,
        Class::S3Latency,
        Class::EndpointUnreachable,
        Class::TokenServerUnreachable,
        Class::OffsiteUnreadable,
        Class::OffsitePurgeBurst,
        Class::LatePayment,
        Class::SchemaBehind,
        Class::OffsiteSnapshotStale,
        Class::RestoreAltered,
        Class::RestoreUnreported,
        Class::MemoryUnread,
        Class::OperatorOrders,
    ];

    /// The class's entry in the text table.
    pub fn rule(self) -> &'static Rule {
        // RULES lists every class in the enum's order (a test checks it), so the first lookup
        // hits; the search and the fallback only keep this total
        RULES
            .get(self as usize)
            .filter(|r| r.class == self)
            .or_else(|| RULES.iter().find(|r| r.class == self))
            .unwrap_or(&FALLBACK)
    }

    /// The class's name in keys, mutes and the CLI (`node-down`).
    pub fn id(self) -> &'static str {
        self.rule().id
    }

    /// The class named `id`.
    pub fn from_id(id: &str) -> Option<Class> {
        let id = id.trim();
        RULES.iter().find(|r| r.id == id).map(|r| r.class)
    }
}

/// One class's entry in the text table: the only words a notice is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    /// The class this entry speaks for; [`Class::rule`] finds it by this.
    pub class: Class,
    /// The class's name in keys, mutes and the CLI.
    pub id: &'static str,
    /// How urgent the class is: the notice's first word and the order the rate limit sends in.
    pub severity: Severity,
    /// What the alert is about; it decides the key's suffix (`:n<node>`, `:b<block>`, none).
    pub subject: SubjectKind,
    /// The notice when the page opens. `{node}` and `{block}` stand for the ids, nothing else is
    /// ever put in.
    pub title: &'static str,
    /// The notice when the page resolves; empty for a class that ends without one (an event, a
    /// test, a summary).
    pub cleared: &'static str,
    /// What the operator does about it, shown in AzCtl and by `azctl alerts list`.
    pub todo: &'static str,
    /// When the page opens, in words (`azctl alerts rules`); the numbers are the constants below.
    pub when: &'static str,
    /// The shortest time between two notices of the same key, across resolutions, so a flapping
    /// condition does not notify on every swing.
    pub dedup_secs: Secs,
    /// How long the condition must be gone before the page resolves (0: at once).
    pub clear_secs: Secs,
    /// The class is an event: it holds for a window after the evidence and then closes quietly.
    pub event: bool,
}

/// A node without a heartbeat this long is down for `node-down`. The block rules count a node
/// down much sooner ([`crate::paging::HEARTBEAT_DOWN_SECS`]); a single node only notifies once a
/// reboot or an upgrade could not explain the silence.
pub const NODE_DOWN_SECS: crate::units::Secs = crate::units::Secs::new(600);
/// A registered node that never reported is down only after this long (it may still be booting
/// for the first time).
pub const NEVER_REPORTED_SECS: crate::units::Secs = crate::units::Secs::new(3600);
/// A boot that is not serving this long after it started is stuck; also how long a hand-over may
/// wait for the next boot.
pub const BOOT_STUCK_SECS: crate::units::Secs = crate::units::Secs::new(900);
/// A crash-loop rollback or a lost chunk stays open this long.
pub const EVENT_WINDOW_SECS: crate::units::Secs = crate::units::Secs::new(86_400);
/// The node's SNTP sync must fail this long (two periodic attempts) before it notifies.
pub const TIME_SYNC_SECS: crate::units::Secs = crate::units::Secs::new(3600);
/// A heartbeat stamped this far from the control database's clock (either way), or this far in
/// the future of the reader's, means the node's clock is off.
pub const CLOCK_AHEAD_SECS: crate::units::Secs = crate::units::Secs::new(120);
pub const FIREWALL_SECS: crate::units::Secs = crate::units::Secs::new(600);
/// A node looks at its memory every 2 seconds. After so long without an answer it is no slip.
pub const MEMORY_UNREAD_SECS: crate::units::Secs = crate::units::Secs::new(120);
pub const DNS_FALLBACK_SECS: crate::units::Secs = crate::units::Secs::new(1800);
pub const DNS_STALE_SECS: crate::units::Secs = crate::units::Secs::new(900);
/// A certificate notifies this long before it ends: two weeks to renew it.
pub const CERT_WARN_SECS: crate::units::Secs = crate::units::Secs::new(14 * 86_400);
/// Transient failures in a row (5-minute ticks) after which a node's renewal counts as failing.
pub const RENEWAL_FAILING_ATTEMPTS: i64 = 6;
/// A node's `tls_expired` event counts this long (the node reports it hourly).
pub const TLS_EXPIRED_WINDOW_SECS: crate::units::Secs = crate::units::Secs::new(2 * 3600);
/// A block without the next epoch's sealed secret notifies this long before that epoch starts.
pub const EPOCH_WARN_SECS: crate::units::Secs = crate::units::Secs::new(3 * 86_400);
pub const REPAIR_STUCK_SECS: crate::units::Secs = crate::units::Secs::new(2 * 3600);
/// A node's copy of the control tables this old is stale; the node refuses writes after a day.
pub const CONTROL_STALE_SECS: crate::units::Secs = crate::units::Secs::new(1800);
/// The token server's error events of this last stretch notify.
pub const SERVER_ERRORS_SECS: crate::units::Secs = crate::units::Secs::new(3600);
/// The token server ticks hourly; three missed ticks notify.
pub const TOKEN_SERVER_STALLED_SECS: crate::units::Secs = crate::units::Secs::new(3 * 3600);
/// A canary without a finished round for this long has stopped (`canary-stalled`).
pub const CANARY_STALLED_SECS: crate::units::Secs = crate::units::Secs::new(3 * 3600);
/// A canary that never finished a round warns this long after the first server was registered
/// (`canary-stalled`, ENTERPRISE27 M41): a cluster that stores bytes has its canary running.
pub const CANARY_FIRST_SECS: crate::units::Secs = crate::units::Secs::hours(24);
/// The control database's last off-site export this old is stale (`backup-stale`): the export
/// runs daily, so two hours of retries pass before it pages.
pub const BACKUP_STALE_SECS: crate::units::Secs = crate::units::Secs::new(26 * 3600);
/// The window the customer-facing S3 alerts judge (ENTERPRISE27 M39): `block_stats` holds a row
/// every [`BLOCK_STATS_PERIOD`] from each block's leader.
pub const S3_WINDOW_SECS: crate::units::Secs = crate::units::Secs::mins(15);
/// How often a block's leader writes a `block_stats` row: one sample of the window. The node takes its own
/// cadence from this constant (azinit `status.rs`), so the cover below cannot drift from what it covers
/// (X-AR6-e9b1bdba-3).
pub const BLOCK_STATS_PERIOD: crate::units::Secs = crate::units::Secs::mins(5);
/// `s3-errors`: this share (in percent) of the window's requests ended in a server error...
pub const S3_ERROR_PERCENT: i64 = 5;
/// ... of at least this many requests (a quiet block's single failure pages nobody).
pub const S3_MIN_REQUESTS: i64 = 200;
/// `s3-latency`: every sample of the window had a p99 at least this long...
pub const S3_P99_MS: crate::units::Millis = crate::units::Millis::new(2_000);
/// ... and the window held at least this many samples.
pub const S3_MIN_SAMPLES: i64 = 2;
/// How long a datacenter's outage covers the customer-facing S3 alerts after it ended: the window
/// they judge ([`S3_WINDOW_SECS`]) and one sample ([`BLOCK_STATS_PERIOD`]), so a sample written just
/// after the datacenter answered again, which still holds the outage's errors, is out of the window
/// before the cover ends. The RULES texts of `s3-errors` and `s3-latency` say its minutes (a test holds them).
pub const DC_COVER_SECS: crate::units::Secs =
    crate::units::Secs::new(S3_WINDOW_SECS.get() + BLOCK_STATS_PERIOD.get());
/// A bucket move's sweep pending this long after its freeze pages its destination block
/// (`move-sweep-pending`): the move tries it for five minutes itself first.
pub const MOVE_SWEEP_GRACE_SECS: crate::units::Secs = crate::units::Secs::new(15 * 60);
/// A bucket move's write freeze still on its source block this long pages it (`move-frozen`): a
/// move holds writes for seconds, so this one stopped in its freeze.
pub const MOVE_FROZEN_SECS: crate::units::Secs = crate::units::Secs::new(3600);
/// An operator's grant on a customer's bucket in live (`operator-credential`) is told about
/// within this long of it; each hour's grants make one notice.
pub const OPERATOR_CREDENTIAL_WINDOW_SECS: crate::units::Secs = crate::units::Secs::new(3600);
/// A request nobody reported on is told within this long of the token server's tick that found it; the page closes a day after the last notice
/// (`restore-unreported`, ARCH29 9.11.5).
pub const RESTORE_UNREPORTED_WINDOW_SECS: crate::units::Secs = crate::units::Secs::new(86_400);
/// A node's Turso token notifies this long before it ends (the upkeep renews 4 days ahead of
/// the end of a 7-day token, every hour: a day of failed renewals).
pub const NODE_TOKEN_WARN_SECS: crate::units::Secs = crate::units::Secs::new(3 * 86_400);
/// The token server's and the watcher's own Turso tokens notify this long before they end.
pub const SERVICE_TOKEN_WARN_SECS: crate::units::Secs = crate::units::Secs::new(14 * 86_400);
/// Dropped log lines or events count this long.
pub const LOGS_DROPPED_WINDOW_SECS: crate::units::Secs = crate::units::Secs::new(3600);
/// At most this many notices go out in one run ...
pub const MAX_NOTICES_PER_RUN: usize = 10;
/// ... and this many in an hour; what is over waits, and one [`Class::More`] notice per hour says so.
pub const MAX_NOTICES_PER_HOUR: usize = 30;
/// Resolved pages this old are not announced any more (a run that failed for a day does not send
/// a burst of stale all-clears).
pub const RESOLVED_NOTICE_SECS: crate::units::Secs = crate::units::Secs::new(86_400);
/// A test page nobody could be told about closes after this long.
pub const TEST_EXPIRES_SECS: crate::units::Secs = crate::units::Secs::new(86_400);

/// The text table: one entry per [`Class`], in the enum's order.
pub static RULES: [Rule; 65] = [
    Rule {
        class: Class::BlockDown,
        id: "block-down",
        severity: Severity::Critical,
        subject: SubjectKind::Block,
        title: "block {block} cannot serve",
        cleared: "block {block} serves again",
        todo: "The Overview page shows which of its nodes are down. Look at each one's last boot (`azctl node logs <node> --boot`) and reset a hung server (`azctl node reset`). The block serves again as soon as enough of its nodes report.",
        when: "more of the block's nodes are down (no heartbeat for 2 minutes, or not ready) than it can lose: its parity for a laid-out block; for a block with no parity, as every cluster's is, none of one or two servers, one of three to five, two from six",
        dedup_secs: Secs::mins(30),
        clear_secs: Secs::mins(5),
        event: false,
    },
    Rule {
        class: Class::BlockSecondFault,
        id: "block-second-fault",
        severity: Severity::Critical,
        subject: SubjectKind::Block,
        title: "block {block} has lost its redundancy and a second problem appeared",
        cleared: "block {block} is back within its redundancy",
        todo: "The block still serves, but one more failure stops it. The Overview and Disks pages show what failed. Bring the down node back or move the data off the failing disk first (`azctl node replace`, `azctl disk evacuate`).",
        when: "the block has lost its redundancy margin and a second problem appeared: another node down, a failed disk, or SMART warnings on a peer during a repair",
        dedup_secs: Secs::mins(30),
        clear_secs: Secs::mins(5),
        event: false,
    },
    Rule {
        class: Class::NodeDown,
        id: "node-down",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) stopped reporting",
        cleared: "node {node} (block {block}) reports again",
        todo: "Look at the node's last boot (`azctl node logs {node} --boot`). If the server hangs, reset it (`azctl node reset`); if it is gone, replace it (`azctl node replace`).",
        when: "the node sent no heartbeat for 10 minutes (one that never reported: registered over an hour ago); not while its block cannot serve (its boot's own page stands beside it: only a boot row the node signed could explain a silence, and none is signed yet)",
        dedup_secs: Secs::hours(1),
        clear_secs: Secs::mins(5),
        event: false,
    },
    Rule {
        class: Class::UpgradeStuck,
        id: "upgrade-stuck",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) did not come up after the last update",
        cleared: "node {node} (block {block}) serves after the update",
        todo: "Halt the rollout (`azctl rollout halt`: the way forward stops on every node, a rollback the release key allowed is still followed) and read the boot's lines (`azctl node logs {node} --boot`). If the new release is at fault, roll back (`azctl rollback <version>`).",
        when: "the newest boot is an update and does not serve 15 minutes after it started, or the node handed over to an update 15 minutes ago and no newer boot came",
        dedup_secs: Secs::hours(1),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::UpgradeRolledBack,
        id: "upgrade-rolled-back",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) went back to its previous release after the last update",
        cleared: "node {node} (block {block}) booted without a rollback",
        todo: "The node runs its previous release again. Halt the rollout (`azctl rollout halt`: the way forward stops, the way back stays open) and read why the new release did not come up (`azctl node logs {node} --boot`).",
        when: "the newest boot reports a rollback of another release: the update did not come up and the old slot booted",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::CrashLoopRollback,
        id: "crash-loop-rollback",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) kept crashing and rolled its release back",
        cleared: "",
        todo: "The storage daemon failed to start five times in ten minutes and init went back to the other slot. Halt the rollout (`azctl rollout halt`: the way forward stops, the way back stays open) and read the crashed boot's lines (`azctl node logs {node} --boot`).",
        when: "a boot of the last 24 hours rolled its own release back",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::BootStuck,
        id: "boot-stuck",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) did not finish booting",
        cleared: "node {node} (block {block}) finished booting",
        todo: "Read how far the boot got and its last warning (`azctl node logs {node} --boot`); a missing disk or a network without an address shows there.",
        when: "the newest boot (not an update) does not serve 15 minutes after it started",
        dedup_secs: Secs::hours(1),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::TimeSync,
        id: "time-sync",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) cannot reach a time server, its clock is not synchronized",
        cleared: "node {node} (block {block}) has a synchronized clock again",
        todo: "Check that the node reaches its time servers (node.toml `ntp`, `azctl firewall status`). A wrong clock makes signatures, credentials and certificates fail.",
        when: "the node reports its time sync failing for an hour, or its newest boot never set the clock 15 minutes after it started, or its heartbeat is stamped more than 2 minutes in the future",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::mins(15),
        event: false,
    },
    Rule {
        class: Class::Firewall,
        id: "firewall",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) failed to apply its firewall",
        cleared: "node {node} (block {block}) has its firewall up",
        todo: "The node serves without its firewall: the cluster port is still behind mutual TLS and the admin port behind its token. See why (`azctl firewall status`) and apply it again (`azctl firewall sync`).",
        when: "the node reports its firewall failed for 10 minutes",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::mins(5),
        event: false,
    },
    Rule {
        class: Class::DnsFallback,
        id: "dns-fallback",
        severity: Severity::Notice,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) resolves names through the fallback resolvers only",
        cleared: "node {node} (block {block}) resolves names through its own resolvers again",
        todo: "The node's own resolvers do not answer and the fallback resolvers do. Check the resolvers in node.toml (`dns`) and the node's network (`azctl dns check`).",
        when: "only the fallback resolvers answer the node, for 30 minutes",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::mins(15),
        event: false,
    },
    Rule {
        class: Class::DnsStale,
        id: "dns-stale",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) serves stale DNS answers because no resolver answers",
        cleared: "node {node} (block {block}) has fresh DNS answers again",
        todo: "No resolver answers the node, so it keeps using its last good answers. See which names (`azctl dns stale`) and check the node's network (`azctl dns check`).",
        when: "the node serves a name from a stale answer, for 15 minutes",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::mins(15),
        event: false,
    },
    Rule {
        class: Class::CertExpiring,
        id: "cert-expiring",
        severity: Severity::Warning,
        subject: SubjectKind::Block,
        title: "block {block}'s TLS certificate ends within 14 days",
        cleared: "block {block}'s TLS certificate was renewed",
        todo: "Renew it (`azctl cert renew`); `azctl cert schedule` shows when renewals run.",
        when: "the block's TLS certificate ends within 14 days",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::CertExpired,
        id: "cert-expired",
        severity: Severity::Critical,
        subject: SubjectKind::Block,
        title: "block {block}'s TLS certificate has expired and clients refuse it",
        cleared: "block {block}'s TLS certificate is valid again",
        todo: "Clients refuse every HTTPS connection to the block. Renew it now (`azctl cert renew`, and `azctl cert renew --failover` for the failover domain).",
        when: "the block's certificate has ended, or one of its nodes reported serving an expired one in the last 2 hours",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::NodeCertExpiring,
        id: "node-cert-expiring",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) has its own TLS certificate ending within 14 days",
        cleared: "node {node} (block {block}) has a renewed TLS certificate",
        todo: "The token server renews it at two thirds of its life and did not. `azctl cert status` shows the node's order and why it stopped; `azctl cert setup` checks the challenge delegation and the CAA records.",
        when: "the node's own certificate (tls_node_certs) ends within 14 days",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::CertRenewalFailing,
        id: "cert-renewal-failing",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) cannot get its TLS certificate renewed",
        cleared: "node {node} (block {block}) gets its TLS certificate renewed again",
        todo: "`azctl cert status` shows the order and the CA's words. A refused request: the node's CSR or its rows. A failed challenge: the _acme-challenge CNAME of its names (`azctl cert setup`). The CA or the DNS API not answering: the order is tried again; a failed one again after 6 hours.",
        when: "the node's renewal order failed, or the CA or the DNS API has not answered for 30 minutes",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::DcLoss,
        id: "dc-loss",
        severity: Severity::Warning,
        subject: SubjectKind::Block,
        title: "block {block} would not survive the loss of one datacenter",
        cleared: "block {block} survives the loss of any one datacenter",
        todo: "See where the block's pieces are (`azctl block placement`) and move a node to another datacenter (`azctl node move`).",
        when: "every node's datacenter is known and losing one datacenter would leave the block unreadable or without a Raft majority (for a block with no parity, whose servers join past its slots: its servers are in fewer than three datacenters), or a node of the block reports a datacenter away for 5 minutes (its writes go around it)",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::RepairStuck,
        id: "repair-stuck",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) has a repair that made no progress for 2 hours",
        cleared: "node {node} (block {block}) makes repair progress again",
        todo: "See the repair's progress (`azctl repair <block>`) and the node's warnings (`azctl logs --node {node} --level warn`). A peer that is down holds the repair until it is back.",
        when: "the node has missing pieces and not one was repaired for 2 hours",
        dedup_secs: Secs::hours(12),
        clear_secs: Secs::mins(15),
        event: false,
    },
    Rule {
        class: Class::ChunksLost,
        id: "chunks-lost",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) reported lost chunks",
        cleared: "",
        todo: "Data was lost: a chunk had fewer pieces left than it needs. Read the node's errors (`azctl logs --node {node} --level error`) and follow the data-loss runbook.",
        when: "the node reported a lost piece in the last 24 hours",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::PgAtRisk,
        id: "pg-at-risk",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) has placement groups at 4 of 6 shards for more than an hour",
        cleared: "",
        todo: "One more failed disk in those groups loses data. Run `azctl check` and `azctl disks`: find the failed or missing disks, keep the server running, and see `azctl repair status` for the backlog (a paused repair: `azctl repair resume`).",
        when: "the node reported a placement group at 4 of 6 shards or fewer for more than an hour in the last 24 hours",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::MapRefused,
        id: "map-refused",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) refused a cluster map: forged, older than its own, or forked",
        cleared: "",
        todo: "Someone published a map the operator's key did not sign, deleted the newest maps, or signed two maps for one epoch. Read the node's errors (`azctl logs --node {node} --level error`), compare `azctl map show` and `azctl map key show`; if you did not do it, rotate the Turso token and the map key.",
        when: "the node refused a map row as forged, older than the epoch it holds, forked or off the hash chain in the last 24 hours",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::DiskFailed,
        id: "disk-failed",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) has a failed disk",
        cleared: "node {node} (block {block}) has no failed disk any more",
        todo: "See the disk, its bay and serial (`azctl disk life {node}`): its groups heal from the other disks already. Swap it, then `azctl disk replace <serial> --dead` takes it out of the map and enrolls the new disk (burn-in first).",
        when: "the node reports a failed disk",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::mins(15),
        event: false,
    },
    Rule {
        class: Class::DiskAttention,
        id: "disk-attention",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) has a data disk that needs the operator",
        cleared: "",
        todo: "A disk should drain, is safe to pull, failed its burn-in, runs hot, has no SMART reading, the map lets in a disk the node never burned in, or its compaction window was given up on two nights in a row because more shards of it fail their checks than one window may take out (its cable or controller is the first suspect: its dead bytes are not reclaimed and it fills). `azctl disk life {node}` names the disk, its bay and serial, and the next command.",
        when: "the node reported a disk that needs the operator in the last 24 hours (a disk whose SMART cannot be read is reported again every 12 hours while that lasts, so the page stays open until a reading returns; a compaction window given up on two nights in a row is reported again every night it goes on)",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::DisksServerWide,
        id: "disks-server-wide",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}): most of its data disks show the same fault at once",
        cleared: "",
        todo: "One symptom on most disks at the same time is the server's: a controller, a backplane, a cable, the kernel or its driver, not that many disks failing together, so no disk was advised to drain for it (draining them all at once has nowhere to go). `azctl disk life {node}` shows the symptom on each disk; read the kernel's log (`azctl logs --node {node} --level warn`), check the controller, its firmware and the cables. Drain no disk by hand for it.",
        when: "the node reported one symptom on most of its data disks at once in the last 24 hours",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::MetaCorrupt,
        id: "meta-corrupt",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) found damage in its metadata group's files",
        cleared: "",
        todo: "A copy of the Raft log was left out or a row failed its check, meta.db failed its check, or a snapshot no longer matches its hash. Read the node's errors (`azctl logs --node {node} --level error`, kind meta_corrupt) and `/admin/status` store_v1.meta; replace the failing device; the recovery steps are in planning/architecture.md section 2.16.",
        when: "the node reported damage to a metadata copy in the last 24 hours",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::OffsiteLag,
        id: "offsite-lag",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}): the off-site copy is more than an hour behind",
        cleared: "",
        todo: "A disaster now would lose more than the last hour of writes. `azctl offsite status --node {node}` shows the lag and the last error (the WebDAV target unreachable, full, or its password changed).",
        when: "the node reported the off-site copy more than an hour behind in the last 24 hours",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::OffsiteMissing,
        id: "offsite-missing",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) has no off-site copy configured",
        cleared: "",
        todo: "With one server the off-site copy is the only backup: a lost server now loses every customer's data. Add the [offsite] section to node {node}'s node.toml (url, user, password from `<env>/offsite.*` in the secrets repo), then `azctl offsite status --node {node}` until the first round is copied, and run a restore drill (`azctl offsite restore`).",
        when: "the node that leads its metadata group reported in the last 24 hours that no [offsite] is configured (it says so every hour)",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::OffsiteGap,
        id: "offsite-gap",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}): the off-site copy lost or damaged objects",
        cleared: "",
        todo: "The copy's audit found files the WebDAV target no longer lists, sidecars gone, or bytes that do not match their hashes; it wrote each one again from the server. `azctl offsite status --node {node}` shows the last audit and the gaps it could not write again. A target that keeps losing files is not a backup: ask the provider, and run a restore drill (`azctl offsite restore`) once the next audit finds nothing.",
        when: "the node reported a gap in the off-site copy in the last 24 hours (the audit runs every 6 hours, the node_config knob `offsite_audit_secs`)",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::ControlStale,
        id: "control-stale",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) cannot refresh its copy of the control database",
        cleared: "node {node} (block {block}) refreshed its copy of the control database",
        todo: "The node serves from its last copy and refuses writes once it is a day old. Read its warnings (`azctl logs --node {node} --level warn`); a refused signed row or an expired token shows there.",
        when: "the node's copy of the control tables is older than 30 minutes",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::mins(5),
        event: false,
    },
    Rule {
        class: Class::TokenServerErrors,
        id: "token-server-errors",
        severity: Severity::Warning,
        subject: SubjectKind::None,
        title: "the token server reports errors",
        cleared: "the token server reported no errors for an hour",
        todo: "Read the token server's errors on the Logs page (node 0, level error).",
        when: "the token server recorded an error in the last hour",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::TokenServerStalled,
        id: "token-server-stalled",
        severity: Severity::Warning,
        subject: SubjectKind::None,
        title: "the token server's hourly upkeep stopped",
        cleared: "the token server's hourly upkeep runs again",
        todo: "Without it block secrets and node tokens are not renewed. Check the token Worker's cron trigger at Cloudflare and its log (`npx wrangler tail`).",
        when: "the token server's hourly upkeep has not run for 3 hours (once it has reported at all)",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::NodeTokenEnding,
        id: "node-token-ending",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) has a database token that ends within 3 days",
        cleared: "node {node} (block {block}) has a renewed database token",
        todo: "The token server renews node tokens 4 days ahead and did not renew this one. Renew it by hand (`azctl node token renew`) and read the token server's errors.",
        when: "the node's Turso token ends within 3 days",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::TokenServerTokenEnding,
        id: "token-server-token-ending",
        severity: Severity::Warning,
        subject: SubjectKind::None,
        title: "the token server's database token ends within 14 days",
        cleared: "the token server's database token was renewed",
        todo: "Make a new one at Turso (its dashboard, or `turso db tokens create <database> --expiration 90d`; `azctl jwt` signs only for a local sqld), put it into the secrets repo (`token-server.control_token`) and install it (`azctl secrets push token-server`).",
        when: "the token server's own Turso token ends within 14 days",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::WatcherTokenEnding,
        id: "watcher-token-ending",
        severity: Severity::Warning,
        subject: SubjectKind::None,
        title: "the watcher's database token ends within 14 days",
        cleared: "the watcher's database token was renewed",
        todo: "Make a new one at Turso that reaches only the watcher's tables (fine-grained permissions: the tables iso/crates/azlin-proto/src/authority.rs gives the watcher; Setup's database step makes it so), put it into the secrets repo (`watcher.control_token`) and install it (`azctl secrets push watcher`).",
        when: "the watcher's own Turso token ends within 14 days",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::SecretsEnding,
        id: "secrets-ending",
        severity: Severity::Critical,
        subject: SubjectKind::Block,
        title: "block {block} is missing the sealed block secret for the current or the next period",
        cleared: "block {block} has its sealed block secrets",
        todo: "Credentials of that period will not verify. Seal it now (`azctl block secret-rotate <block>`) and check the token server's upkeep.",
        when: "the block has no sealed secret for the current epoch, or none for the next one within 3 days of it",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::LogsDropped,
        id: "logs-dropped",
        severity: Severity::Notice,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) dropped log lines",
        cleared: "node {node} (block {block}) ships all its log lines again",
        todo: "Some log lines did not reach Turso; the node's local ring may still hold them (`azctl node logs {node}`). Frequent drops mean the node logs too much or Turso refuses its writes.",
        when: "the node's boot counted dropped log lines, or the node reported dropped events, in the last hour",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::hours(1),
        event: false,
    },
    Rule {
        class: Class::CapacityGrowth,
        id: "capacity-growth",
        severity: Severity::Warning,
        subject: SubjectKind::None,
        title: "the sold quota passed the growth threshold of the capacity",
        cleared: "the sold quota is below the growth threshold again",
        todo: "Order capacity before the tiers close: on one server, fill its free bays or order servers 2 and 3 in other datacenters. The Prices page shows the sold quota against the capacity (`azctl prices show`).",
        when: "the token server's capacity status says the sold quota passed the active ladder's growth alert (70 % of the sellable capacity by default)",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::TierFill,
        id: "tier-fill",
        severity: Severity::Warning,
        subject: SubjectKind::None,
        title: "the customers of a big tier fill their quota toward 100 %",
        cleared: "the fill of the big tiers is below its alert again",
        todo: "A big tier's margin shrinks as it fills. Read the fill trend and the margins by fill on the Prices page; raise the big tiers' prices for new customers (`azctl prices draft`, `plan`, `apply`) and plan capacity.",
        when: "a watched tier's average fill passed the ladder's fill alert, or its 30-day trend reaches 100 % within 90 days",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::TierClosed,
        id: "tier-closed",
        severity: Severity::Notice,
        subject: SubjectKind::None,
        title: "tiers are closed: their quota no longer fits, or their issuer key is missing",
        cleared: "every tier of the ladder is sold again",
        todo: "New customers see them as temporarily unavailable, and each refusal is counted. Add capacity, or push the year's issuer keys (`azctl secrets status`, `azctl secrets issuer-keys`).",
        when: "the token server's capacity status lists a closed tier of the active ladder",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::PaymentReversal,
        id: "payment-reversal",
        severity: Severity::Warning,
        subject: SubjectKind::None,
        title: "a SEPA debit came back or a payment was charged back: decide what happens",
        cleared: "every SEPA return and chargeback is decided",
        todo: "`azctl payments list` shows the open ones. A first one costs at most one period: `azctl payments accept <event>` keeps the drive running; `azctl payments stop-mandate <event>` stops issuing period tokens to that mandate (a repeat on a mandate stops it by itself).",
        when: "a SEPA return or chargeback of the last 30 days has no decision recorded",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::Test,
        id: "test",
        severity: Severity::Notice,
        subject: SubjectKind::None,
        title: "this is a test alert",
        cleared: "",
        todo: "Nothing to do: it checks that alerts reach you.",
        when: "`azctl alerts test` or the test button in AzCtl",
        dedup_secs: Secs::ZERO,
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::More,
        id: "more",
        severity: Severity::Notice,
        subject: SubjectKind::None,
        title: "more alerts are waiting than the rate limit lets through",
        cleared: "",
        todo: "AzCtl's Alerts page lists every open alert.",
        when: "more notices are due than 10 per run or 30 per hour",
        dedup_secs: Secs::hours(1),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::DailyReport,
        id: "daily-report",
        severity: Severity::Notice,
        subject: SubjectKind::None,
        title: "the daily report is ready",
        cleared: "",
        todo: "Read it with `azctl report`.",
        when: "once a day from 07:00 UTC while servers are registered (the watcher), or `azctl report --discord`",
        dedup_secs: Secs::ZERO,
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::CanaryFailed,
        id: "canary-failed",
        severity: Severity::Critical,
        subject: SubjectKind::None,
        title: "the storage canary read back lost or wrong bytes",
        cleared: "",
        todo: "Customer data may be damaged the same way. Read the round's detail (`azctl canary --report`), then the nodes' events of that time (`azctl incident`), and verify a test drive (`azctl verify`).",
        when: "a canary round in the last day found an object missing, unreadable or with other bytes than it wrote",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::CanaryStalled,
        id: "canary-stalled",
        severity: Severity::Warning,
        subject: SubjectKind::None,
        title: "the storage canary does not run",
        cleared: "the storage canary runs",
        todo: "Nobody checks the stored bytes around the clock until it runs. Start it (`azctl canary --loop`) on its host, or start it again and read why it stopped.",
        when: "the canary has not finished a round for 3 hours, or never one a day after the first server was registered",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::CertUnknown,
        id: "cert-unknown",
        severity: Severity::Critical,
        subject: SubjectKind::None,
        title: "a certificate for our names was issued that we did not ask for",
        cleared: "no unknown certificate for our names is valid any more",
        todo: "The CT logs list a certificate for our names whose serial is none of ours (`select * from ct_certs where known = 0`: names, issuer, dates; crt.sh shows it whole). Treat it as a stolen challenge or a mis-issuing CA: check the _acme-challenge CNAMEs and the CAA records (`azctl cert setup`), rotate the challenge-zone token, and ask the issuer to revoke it. Once explained, `update ct_certs set known = 1 where serial = ...`.",
        when: "the daily CT check (crt.sh, every domain of tls_domains) found an unexpired certificate whose serial is not in tls_certs or tls_node_certs and that was logged after the watcher first looked",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::BackupStale,
        id: "backup-stale",
        severity: Severity::Warning,
        subject: SubjectKind::None,
        title: "the control database has had no off-site export for over a day",
        cleared: "the control database was exported off site again",
        todo: "Accounts, payments, the tax journal and the cluster maps have no fresh copy outside Turso. The node(s) node_config turso_export_nodes names export them every day; their warnings say why it failed (`azctl logs --level warn`, kind backup_export): no export token yet (the token server's upkeep seals one within the hour), no `env` or `recipients` in node.toml's [offsite], the WebDAV target, or Turso. Make one by hand now (`azctl backup export --offsite`), then fix the server's export.",
        when: "node_config turso_export_nodes names an export node, and the newest export of the control database that went off site (an info backup_export event) is more than 26 hours old, or there is none of the last 3 days",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::TlsPin,
        id: "tls-pin",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) refused a certificate under none of the roots it pins",
        cleared: "",
        todo: "The control database (Turso) or an encrypted DNS server showed the node a certificate it does not trust: either that service moved to another CA, or something between them is not who it says. The node's errors name which (`azctl logs --node {node} --level error`, kind tls_pin); RUNBOOKS.md, The control plane's certificate is refused, has the steps. Every node at once: the service changed its CA; one node: look at its network.",
        when: "the node reported a certificate under none of its pinned roots in the last 24 hours (each far end at most once an hour)",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::MetaDiskFull,
        id: "meta-disk-full",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}): the disk that holds its metadata is full",
        cleared: "",
        todo: "While the disk that holds the node's metadata group (meta.db, the Raft log, its snapshots) has almost no room, the node takes no new writes (503) and a snapshot waits; reads go on, and writes resume by themselves once there is room. The node's errors name the path (`azctl logs --node {node} --level error`, kind disk_full). Free space on that disk, or move the node to a server with a larger SSD for the metadata (`azctl node move` with --meta-disk). A data disk that fills is no page: new shards go to the other disks.",
        when: "the node reported its metadata disk full (an error disk_full event) in the last 24 hours",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::OperatorCredential,
        id: "operator-credential",
        severity: Severity::Notice,
        subject: SubjectKind::None,
        title: "an operator made access to a customer's bucket in live",
        cleared: "",
        todo: "For your information: someone with the live keychain made temporary credentials (`azctl creds`, 12 hours) or a long-lived S3 key (`azctl key create`) on a customer's bucket. `azctl audit --action creds` and `azctl audit --action key-create` show who, when and for which bucket, signed by that operator's audit key. Nothing to do if it was planned; if not, revoke the key (`azctl key revoke <id>`) and find out whose computer made it.",
        when: "azctl wrote an operator_credential event (beside the audit row of creds or key create, in live only) in the last hour",
        dedup_secs: Secs::hours(1),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::MoveSweepPending,
        id: "move-sweep-pending",
        severity: Severity::Warning,
        subject: SubjectKind::Block,
        title: "a bucket move onto block {block} has its sweep pending",
        cleared: "the sweep of the bucket move onto block {block} is done",
        todo: "A bucket switched to this block, but the sweep that brings over what its old block took in the last seconds before the switch (late writes, the owner's deletes) is not done: until it is, a file deleted then may still be here and a late write may be missing. The old copy is kept meanwhile. AzCtl: Capacity, Buckets, Finish move on the bucket's row (or `azctl bucket sweep <bucket>`; `azctl bucket list` names it). It waits for every node of both clusters to run a release that reads a move's entries, then runs the sweep again until it is done.",
        when: "a bucket's bucket_move_freeze knob names another block than its row for 15 minutes: the move switched and its sweep is not done",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::MoveFrozen,
        id: "move-frozen",
        severity: Severity::Critical,
        subject: SubjectKind::Block,
        title: "a bucket move stopped in its write freeze on block {block}",
        cleared: "no bucket move holds writes on block {block} any more",
        todo: "A bucket move froze a bucket of this block for its final pass (writes are refused read_only_moving, the owner's deletes and reads go on) and has not switched for over an hour: azctl stopped while it ran. Its writes wait until the move goes on: `azctl bucket move <bucket> --to <the block it was moving to>` resumes it (`azctl node-config` lists the knob bucket_move_freeze:<bucket> and bucket_move:<bucket>, which names both blocks).",
        when: "a bucket's bucket_move_freeze knob names its row's own block for over an hour",
        dedup_secs: Secs::hours(1),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::DisksMissing,
        id: "disks-missing",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}): the map names its data disks and none of them is mounted",
        cleared: "",
        todo: "The node serves no shard: it stays not ready and refuses writes until one of its disks mounts (its pieces are rebuilt elsewhere only once the map takes them out). The disks did not come up, or not under their labels: check the server's disks, their cables and controller, and the kernel's log (`azctl logs --node {node} --level warn`); `azctl disk life {node}` lists what the node sees. A server whose disks are gone for good is replaced (`azctl node replace`).",
        when: "the node reported that the map names its data disks and none of them is mounted, in the last 24 hours (repeated every 12 hours while it lasts)",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::S3Errors,
        id: "s3-errors",
        severity: Severity::Critical,
        subject: SubjectKind::Block,
        title: "block {block} fails 5% or more of its customers' S3 requests",
        cleared: "block {block} answers its customers' S3 requests again",
        todo: "Uploads and downloads on this block end in server errors (5xx): customers see them now. AzCtl Health shows the block's servers; each failed request is in its node's log under azlin::request_error (its request id, operation and code). Look for a server down or out of disk, a Raft group without its leader, or Turso unreachable first.",
        when: "over the last 15 minutes the block's leader answered at least 200 S3 requests and 5% or more of them with a server error (block_stats); not while a node of the block counts a datacenter down (in a cluster with one server per datacenter a crashed server is one), nor for 20 minutes after: dc-loss is that outage's page",
        dedup_secs: Secs::hours(1),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::S3Latency,
        id: "s3-latency",
        severity: Severity::Warning,
        subject: SubjectKind::Block,
        title: "block {block} answers its customers' S3 requests slowly",
        cleared: "block {block} answers its customers' S3 requests in time again",
        todo: "One request in a hundred on this block has taken 2 seconds or more for 15 minutes: customers' sync slows down. AzCtl Health shows the block's servers: a slow or failing disk, a repair or rebalance moving much data, a server short of memory, or a network path dropping packets.",
        when: "every 5-minute sample of the last 15 minutes (at least two) put the block's p99 at 2 seconds or more (block_stats); not while a node of the block counts a datacenter down (in a cluster with one server per datacenter a crashed server is one), nor for 20 minutes after: dc-loss is that outage's page",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::EndpointUnreachable,
        id: "endpoint-unreachable",
        severity: Severity::Critical,
        subject: SubjectKind::Block,
        title: "block {block}'s address does not answer from the internet",
        cleared: "block {block}'s address answers from the internet again",
        todo: "Customers cannot reach the block although its servers may report fine: the watcher's GET of the block's address /health failed twice in a row. Check the load balancer's pool and the DNS records (`azctl lb status`), the servers' firewall (`azctl firewall status`) and their certificates (`azctl cert status`).",
        when: "the watcher's GET of the block's endpoint /health, from Cloudflare's network, failed in two runs in a row (4 minutes or more)",
        dedup_secs: Secs::hours(1),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::TokenServerUnreachable,
        id: "token-server-unreachable",
        severity: Severity::Critical,
        subject: SubjectKind::None,
        title: "the token server does not answer at its address",
        cleared: "the token server answers at its address again",
        todo: "Devices cannot refresh their credentials (they last 6-12 hours), sign up or buy storage. Check the token Worker's route and its errors (`npx wrangler tail` in iso/azworker/token), and Cloudflare's status; if Cloudflare is down for long, see the runbook's token server on a VM.",
        when: "the watcher's GET of the token server's /v1/tiers (its TOKEN_URL) failed in two runs in a row (4 minutes or more)",
        dedup_secs: Secs::hours(1),
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::OffsiteUnreadable,
        id: "offsite-unreadable",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}): the off-site copy lacks versions the node cannot read",
        cleared: "",
        todo: "The copier set versions aside so the copy could go on: their bytes do not read on this server (a lost chunk, a disk away) or the target refuses them. They are NOT in the copy, the lag stays 0 and a restore would not bring them back. `azctl offsite status --node {node}` says how many, how long the oldest has waited and why; bring the disk back or let the repair rebuild the chunk, or raise the target's file-size cap. The copier tries them again every round and the page closes a day after the last notice.",
        when: "the node reported in the last 24 hours that versions had been set aside for 6 hours or more (it says so every hour while they wait; the node_config knob `offsite_unreadable_alert_secs`, 0 is off)",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::OffsitePurgeBurst,
        id: "offsite-purge-burst",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}): many purged versions wait to leave the off-site copy",
        cleared: "",
        todo: "Look at what was purged before the copy deletes it: the copy keeps a purged version 14 days. If the purge was not meant (a retention setting, a ban lifted too late, a stale control state), stop the copy's deletions first with `azctl node-config offsite_purge_hold true`, then look (`azctl offsite status --node {node}` shows 'purges waiting'); the copy still holds every version.",
        when: "the node reported in the last 24 hours that more purged versions wait to leave the off-site copy than the node_config knob `offsite_purge_burst` allows (10,000 by default, 0 is off; it says so every hour while they wait)",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::LatePayment,
        id: "late-payment",
        severity: Severity::Warning,
        subject: SubjectKind::None,
        title: "a customer's money arrived after its checkout closed and nothing was handed out for it",
        cleared: "every late payment is answered: refunded, or kept by the operator",
        todo: "The money was taken and nothing was handed out: a payment for a checkout that had expired or been declined, a month of a plan its reversal or its mandate's stop had ended, or a second payment of a checkout paid already. The notice says how many wait and how long the oldest has waited, and it is told again when another one arrives. `azctl payments list --kind paid` shows them: their action says refund it. Refund each at its provider (`azctl payments refund <event>`, for cash by post `azctl payments cash refund`): the provider's webhook books the refund. A late payment that the operator served by hand, or keeps on purpose, is decided with `azctl payments keep <event>` (a second payment's decision is written beside its word, so its refund still leaves the sale); only a payment that still waits takes it - one a refund booked after it answers is refused, and the refusal names the one that waits. The page resolves on the next run once every late payment is refunded or kept. No age closes it.",
        when: "a paid payment event whose action says it arrived late (a closed checkout's payment, a month of a reversed or stopped plan, a second payment) is not answered yet: the reversals of its checkout booked since its first late event (a refund, a SEPA return, a chargeback that no restore undid) do not come to the late money and the operator has not decided on it (`azctl payments keep`); a payment table that cannot be read leaves an open page open and is a problem of the run; a late payment booked since the last run tells an open page again",
        dedup_secs: Secs::ZERO,
        clear_secs: Secs::ZERO,
        event: false,
    },
    Rule {
        class: Class::SchemaBehind,
        id: "schema-behind",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}): the control database is behind this release and work waits for it",
        cleared: "",
        todo: "A table or a column this node's release reads is not in the control database, so what reads it waits: the event names the work (a leader that cannot read the restore queue runs no customer's point-in-time restore, and the token server's poll keeps saying queued). The database was not brought to the schema of this release, or an older backup was restored into it: run `azctl schema apply`, and the node goes on at its next round. The page closes a day after the last notice.",
        when: "the node reported in the last 24 hours that the control database lacks a table or a column its release reads (it says so every hour while that lasts)",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::OffsiteSnapshotStale,
        id: "offsite-snapshot-stale",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}): the off-site copy's newest snapshot is too old for a restore to call whole",
        cleared: "",
        todo: "A restore takes the deletions of the copy from its newest snapshot of the metadata, and that one is older than 48 hours while the node applied entries since (or the copy has none): a restore now would bring back every deletion made since it and its report could not call it whole. The copier asks the node for a fresh one every day and every 15 minutes after a failed ask; the notice names the node's last answer (no Raft core running, the metadata disk full, a clock that cannot be trusted). `azctl offsite status --node {node}` shows the snapshot's age and the last failed ask; fix what the node says, and the next round takes one. The page closes a day after the last notice.",
        when: "the node reported in the last 24 hours that the copy's newest snapshot is older than 48 hours while entries were applied since, or that the copy holds versions and no snapshot for that long (it says so every hour while that lasts)",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::RestoreAltered,
        id: "restore-altered",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}): a restore request row does not verify, or a restore was left half done or contradicts its record",
        cleared: "",
        todo: "The leader of this node's block found either a row of `restore_requests` that the token server's signature does not cover (a node token wrote it or edited a signed column, or the token server signed it with a generation this node no longer trusts: nothing was run for it and nothing was written, so a customer's point-in-time restore may not have run, and the poll says so), or a restore that was left half done (the token server's record says it ended and this node's replica applied only part of it, or it is half applied and past the answers' memory) or whose record contradicts what the replica applied (a node key signed a false report, or a bug). The event names the request and says which; the leader that told it is this node, not the writer. Look at the drive of the customer, at who wrote the row or the record (`azctl incident list`), replace the Turso token of the node you suspect (`azctl node token give <node>`, then revoke the old one at Turso), and have the customer ask again. The page closes a day after the last notice.",
        when: "the node reported in the last 24 hours that a restore request row does not verify, or a restore that is half done or contradicts the token server's record (it says so once per request and, for a window of rows, once a round)",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::RestoreUnreported,
        id: "restore-unreported",
        severity: Severity::Critical,
        subject: SubjectKind::None,
        title: "a customer's restore request is older than the restore reach and nobody reported on it",
        cleared: "",
        todo: "A point-in-time restore a customer asked for is older than an hour and no leader reported that it began or ended it (a signed report of the node that leads the block), so it may never have run: a block without a healthy leader, a node token's rows in front of the leader's cursor, or a leader of a release before the restore latch that wrote no signed report. The customer's poll already says 'not started: ask again'. Look at the leader of the block's `restore` events and at `azctl incident list`; make sure every node of the block runs the release that signs its report; a customer asks again once the leader is healthy. The page closes a day after the last notice.",
        when: "the token server's tick found, in the last 24 hours, restore requests older than an hour that have no verified end and no verified report younger than a day (it says so every five minutes while that lasts)",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::ZERO,
        event: true,
    },
    Rule {
        class: Class::MemoryUnread,
        id: "memory-unread",
        severity: Severity::Warning,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) cannot read how much memory it has left",
        cleared: "node {node} (block {block}) reads its memory again",
        todo: "The node goes on with what runs and with small transfers, and it sends uploads and downloads of more than 4 MiB to the other nodes. Its log names the reason (`azctl node logs {node}`, target azlin::memory): /proc/meminfo is not there, may not be read, or has no `MemAvailable`. A kernel or a release that hides it does so on every node it is rolled out to, so stop a rollout first. A restart changes it only if the file is there afterwards.",
        when: "the node reports for 2 minutes that it cannot read its free memory",
        dedup_secs: Secs::hours(6),
        clear_secs: Secs::mins(5),
        event: false,
    },
    Rule {
        class: Class::OperatorOrders,
        id: "operator-orders",
        severity: Severity::Critical,
        subject: SubjectKind::Node,
        title: "node {node} (block {block}) found something wrong with the operator's signed orders about accounts and keys",
        cleared: "",
        todo: "This node leads the metadata group and reads your signed orders from the tables `account_orders` and `key_ends`. Its log says which of three it is (`azctl logs --node {node} --level error`). A row that does not count: no server obeys it, but if you did not write it, somebody else writes into the control database, so rotate the Turso token and delete the row. More than 20 orders in an hour that lock, ban, archive or erase: if they are not yours, somebody else has your map key, so rotate the map key first and undo the orders with new ones. An order that was not carried out: the log has the reason, for example that only a locked account can be archived.",
        when: "the node reported in the last 24 hours a row that the operator did not sign, an order that was not carried out, or more than 20 orders in one hour that take something away from accounts",
        dedup_secs: Secs::hours(24),
        clear_secs: Secs::ZERO,
        event: true,
    },
];

/// What [`Class::rule`] answers if the table ever lacked a class; never reached (a test checks
/// the table), but it keeps the lookup free of panics.
static FALLBACK: Rule = Rule {
    class: Class::More,
    id: "unknown",
    severity: Severity::Warning,
    subject: SubjectKind::None,
    title: "an alert of an unknown class is open",
    cleared: "",
    todo: "AzCtl's Alerts page lists every open alert.",
    when: "",
    dedup_secs: Secs::hours(1),
    clear_secs: Secs::ZERO,
    event: true,
};

/// One problem that holds now: its class and what it is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Alert {
    /// What kind of problem it is; it picks the text and the windows from [`RULES`].
    pub class: Class,
    /// The node it is about (node classes).
    pub node: Option<i64>,
    /// The block it is about, or the block of its node.
    pub block: Option<i64>,
}

impl Alert {
    pub fn of_node(class: Class, node: i64, block: i64) -> Alert {
        Alert {
            class,
            node: Some(node),
            block: Some(block),
        }
    }

    pub fn of_block(class: Class, block: i64) -> Alert {
        Alert {
            class,
            node: None,
            block: Some(block),
        }
    }

    pub fn plain(class: Class) -> Alert {
        Alert {
            class,
            node: None,
            block: None,
        }
    }

    /// The page's stable identity: one open page per key (`node-down:n7`, `block-down:b2`,
    /// `token-server-errors`).
    pub fn key(&self) -> String {
        key_of(self.class, self.node, self.block)
    }

    pub fn severity(&self) -> Severity {
        self.class.rule().severity
    }

    /// The notice of the page opening.
    pub fn text(&self) -> String {
        render(self.class, self.node, self.block, false)
    }
}

/// The key of a page of `class` about `node` / `block` ([`Alert::key`]).
pub fn key_of(class: Class, node: Option<i64>, block: Option<i64>) -> String {
    let r = class.rule();
    match r.subject {
        SubjectKind::Node => format!("{}:n{}", r.id, node.unwrap_or(0)),
        SubjectKind::Block => format!("{}:b{}", r.id, block.unwrap_or(0)),
        SubjectKind::None => r.id.to_string(),
    }
}

/// The notice of `class` about `node` / `block`: the table's text with the ids put in, and
/// nothing else. `resolved` gives the all-clear.
pub fn render(class: Class, node: Option<i64>, block: Option<i64>, resolved: bool) -> String {
    let r = class.rule();
    if resolved && !r.cleared.is_empty() {
        format!("Azlin resolved: {}.", fill(r.cleared, node, block))
    } else {
        format!(
            "Azlin {}: {}. Open AzCtl.",
            r.severity.as_str(),
            fill(r.title, node, block)
        )
    }
}

/// What to do about `class`, from the table, with the ids put in.
pub fn todo(class: Class, node: Option<i64>, block: Option<i64>) -> String {
    fill(class.rule().todo, node, block)
}

fn fill(text: &str, node: Option<i64>, block: Option<i64>) -> String {
    let id = |v: Option<i64>| v.map(|i| i.to_string()).unwrap_or_else(|| "unknown".into());
    text.replace("{node}", &id(node))
        .replace("{block}", &id(block))
}

/// What a node reports about itself besides the heartbeat (`node_status.conditions`, JSON): when
/// each condition began, absent while it does not hold. The s3d heartbeat writes it; the watcher
/// reads it with [`NodeConditions::parse`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeConditions {
    /// Since when the node serves at least one name from a stale DNS answer (the oldest one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns_stale_since: Option<i64>,
    /// Since when only a fallback resolver tier answers the node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns_fallback_since: Option<i64>,
    /// Since when init's firewall state is `failed` (as s3d first saw it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firewall_failed_since: Option<i64>,
    /// Since when init's SNTP sync fails (at boot or in the periodic sync).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_sync_failed_since: Option<i64>,
    /// When the node last read the control tables from Turso (its copy's age is `now` minus it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_at: Option<i64>,
    /// Since when a whole datacenter has not answered the node, once its writes go around it
    /// (`DC_SUBSTITUTE_SECS` after it went dark): its block survives no further datacenter
    /// loss (`dc-loss`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dc_away_since: Option<i64>,
    /// How long ago this node last counted a whole datacenter down (at most one liveness look while
    /// one is), kept for [`DC_COVER_SECS`] after it answered again; none when it did not within that.
    /// From the moment the node counts it down, before its writes go around it. A span of the node's
    /// own clock, never a stamp: the watcher adds the heartbeat's age (the database's clock) and
    /// compares nothing of the node's clock with its own (ARCH27 K8). The block's `s3-errors` and
    /// `s3-latency` leave the outage to `dc-loss` meanwhile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dc_down_ago: Option<crate::units::Secs>,
    /// Since when the node cannot read how much memory it has left. Until it can, it begins no large transfer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_unread_since: Option<i64>,
}

impl NodeConditions {
    /// The longest `conditions` text read; a longer one (a broken or hostile row) counts as none.
    pub const MAX_BYTES: crate::units::ByteSize = crate::units::ByteSize::new(2048);

    /// The conditions in `text`: absent when it is empty; failed when it is too long or not the
    /// JSON object (K5: read as none, its firewall, time, DNS and control-age pages stayed silent;
    /// the watcher counts it as a problem of its run).
    pub fn parse(text: &str) -> crate::outcome::Read<NodeConditions> {
        use crate::outcome::Read;
        let text = text.trim();
        if text.is_empty() {
            return Read::Absent;
        }
        if text.len() > Self::MAX_BYTES.to_usize() {
            return Read::Failed(format!(
                "{} bytes, over {}",
                text.len(),
                Self::MAX_BYTES.to_usize()
            ));
        }
        match serde_json::from_str(text) {
            Ok(c) => Read::Found(c),
            Err(e) => Read::Failed(e.to_string()),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }
}

/// Since when a condition holds: `prev` while it goes on, `now` when it starts, none once it
/// ends. The node keeps its conditions' starts with it.
pub fn since(prev: Option<i64>, active: bool, now: i64) -> Option<i64> {
    if active {
        Some(prev.unwrap_or(now))
    } else {
        None
    }
}

/// What one watcher run knows, read from the control tables at `now`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    /// The run's time (unix seconds); every threshold counts from it.
    pub now: i64,
    /// Seconds without a heartbeat that count a node as down for the block rules.
    pub down_secs: Secs,
    /// Every block, for the block rules (down, second fault, certificate, secrets, datacenter loss).
    pub blocks: Vec<BlockFacts>,
    /// Every registered node, for the node rules.
    pub nodes: Vec<NodeFacts>,
    /// The token server's and the watcher's own state, for the control-plane rules.
    pub service: ServiceFacts,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlockFacts {
    /// The block's id: the only thing about the block a notice names.
    pub id: i64,
    /// The block's name, for the status page and the block verdicts; never put into a notice.
    pub name: String,
    /// Data pieces per object; with `m` it says how many nodes may be down before it cannot serve.
    pub k: u32,
    /// Parity pieces per object: more than `m` nodes down is `block-down`.
    pub m: u32,
    /// When the block's TLS certificate ends; none for a block without one (plain HTTP).
    pub cert_not_after: Option<i64>,
    /// The epochs the block has a sealed, unexpired block secret for.
    pub sealed_epochs: Vec<u32>,
    /// Whether losing any one datacenter leaves the block whole; none while a node's datacenter
    /// is unknown (no claim either way, so no alert).
    pub survives_dc_loss: Option<bool>,
    /// The freeze time of the oldest bucket move onto this block whose sweep is pending (its
    /// `bucket_move_freeze` knob names another block than the bucket's row).
    pub move_sweep_pending_since: Option<i64>,
    /// The freeze time of the oldest bucket move still in its write freeze on this block (its
    /// knob names the bucket row's own block).
    pub move_frozen_since: Option<i64>,
    /// What the block's customers saw over the last [`S3_WINDOW_SECS`]; none without a sample.
    pub s3: Option<S3Window>,
    /// This run's outside-in probe of the block's address (`GET <endpoint>/health` from the
    /// watcher): answered or not; none when not probed (M40).
    pub probe: Option<bool>,
    /// Since when the block's address has not answered ([`advance_marks`] from the probe marks).
    pub unreachable_since: Option<i64>,
}

/// A block's S3 answers over [`S3_WINDOW_SECS`] (`block_stats`, the leader's 5-minute samples).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct S3Window {
    /// Requests answered.
    pub requests: i64,
    /// Of them, answered with a server error (5xx; a client's own errors do not count).
    pub errors: i64,
    /// The lowest p99 of the samples: every sample was at least this slow.
    pub p99_min_ms: i64,
    /// The samples in the window.
    pub samples: i64,
}

impl S3Window {
    /// `s3-errors`: [`S3_ERROR_PERCENT`] or more of at least [`S3_MIN_REQUESTS`] requests failed.
    pub fn failing(&self) -> bool {
        self.requests >= S3_MIN_REQUESTS
            && self.errors.saturating_mul(100) >= self.requests.saturating_mul(S3_ERROR_PERCENT)
    }

    /// `s3-latency`: at least [`S3_MIN_SAMPLES`] samples, each with a p99 of [`S3_P99_MS`] or more.
    pub fn slow(&self) -> bool {
        self.samples >= S3_MIN_SAMPLES
            && self.p99_min_ms >= i64::try_from(S3_P99_MS.get()).unwrap_or(i64::MAX)
    }
}

/// The boot rows a node signed and the watcher verified (X-AR2-A2): the only input of "does the boot explain the
/// node's silence". A proof was verified for ONE node ([`VerifiedBoot::node_id`]) and [`evaluate_all`] counts it only
/// for the node whose facts hold it: one that names another node sits there by a mistake of whoever built the facts, it
/// counts as none and the run says so (X-DELTA-NODE6-6).
///
/// A COPY of the facts carries none: a proof is the verification of one reading of the rows, and the witness has no
/// `Clone`. `..other.clone()` of a node's facts therefore never hands node 2's proof to node 1; the copy has none, which
/// explains no silence (a page is cheaper than a silent dead node).
///
/// An unsigned row is no proof:
///
/// ```compile_fail,E0308
/// use azlin_proto::alerts::{BootFacts, BootProofs};
/// # fn install(mut proofs: BootProofs, unsigned: BootFacts) {
/// proofs.boot = Some(unsigned);
/// # }
/// ```
///
/// The control: the field holds what [`VerifiedBoot::verify`] made, or nothing.
///
/// ```
/// use azlin_proto::alerts::BootProofs;
/// let proofs = BootProofs::default();
/// assert!(proofs.boot.is_none() && proofs.crash.is_none());
/// ```
#[derive(Debug, Default, PartialEq)]
pub struct BootProofs {
    /// The newest boot row, when its node signed it and the watcher verified the signature. It stands for the boot the
    /// facts' own newest row names: a proof that names another boot counts as none (X-DELTA-NODE8-5).
    pub boot: Option<VerifiedBoot>,
    /// The crash-looped boot's row, signed and verified likewise.
    pub crash: Option<VerifiedBoot>,
}

impl Clone for BootProofs {
    /// A copy carries no proof (see the type).
    fn clone(&self) -> BootProofs {
        BootProofs::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeFacts {
    /// The node's id: the only thing about the node a notice names.
    pub id: i64,
    /// The node's block: a down block covers the node's own `node-down`.
    pub block_id: i64,
    /// The node's name, for the status page; never put into a notice.
    pub name: String,
    /// When the node was registered: a node that never reported counts as down only an hour
    /// after it. The time of the OPERATOR's computer at `server add` (azctl stamps it), read by the
    /// Worker's clock: [`NodeFacts::registered_ago`] is the one place the two meet (X-AR2-C6).
    pub created_at: crate::units::UnixSecs<crate::units::OperatorClock>,
    /// The heartbeat's time, by the node's clock; none if it never sent one.
    pub reported_at: Option<i64>,
    /// How long ago the control database took the node's last heartbeat, by the database's own
    /// clock ([`crate::control::Heard::age`]); none from a node of a release before
    /// `received_at`, whose age is read from `reported_at` as before.
    pub heard_age: Option<crate::units::Secs>,
    /// How far the node's clock ran ahead of the control database's at its last heartbeat
    /// (negative: behind; [`crate::control::Heard::clock_offset`]); none without `received_at`.
    pub clock_offset: Option<i64>,
    /// The heartbeat's readiness; a node that reports but is not ready counts as down for the block.
    pub ready: bool,
    /// Pieces the node should hold and does not and repair can rebuild (a lost chunk's are not
    /// among them, ARCH27 K1-10): a count, or not reported, or unreadable - never taken for 0
    /// (X-AR3-ND2).
    pub missing_pieces: crate::control::Count,
    /// Its placement groups short of shards (`pg_health`); `repair-stuck` watches whether these
    /// and the pieces go down ([`crate::control::repair_of`]). Not reported is a node without
    /// placed storage: no group is short.
    pub pg_short_groups: crate::control::Count,
    /// Disks the node reports as failed (`disk-failed`, and a second fault for its block).
    pub failed_disks: u32,
    /// The node's heartbeat carries no list of failed disks at all (a release before it): `failed_disks` is
    /// then 0 only as a count of nothing, and `disk-failed` is blind for the node (X-AR3-ND2). A reported
    /// empty list is a list ("no disk failed").
    pub failed_disks_unreported: bool,
    /// The node runs placed storage (it reports `pg_health`): each chunk's shards are spread
    /// over its disks, so a failed disk is judged by the placement-group rules, not counted as
    /// a failed piece of its block's stripe.
    pub placed_storage: bool,
    /// Disks with SMART pending or reallocated sectors growing (the block's second-fault rule).
    pub smart_warning_disks: u32,
    /// What the node reports about itself (DNS, firewall, clock, control copy); read only while
    /// its heartbeat is fresh, so a silent node raises only its silence.
    pub conditions: NodeConditions,
    /// When the node's Turso token ends (its own report, else the newest one sealed for it).
    pub token_until: Option<i64>,
    /// The node's newest boot, as its (unsigned) `node_boot` row says it: it pages (`upgrade-stuck`,
    /// `boot-stuck`) and nothing more.
    pub boot: Option<BootFacts>,
    /// The newest boot of the last day that rolled its own release back (a crash loop), as an unsigned
    /// row says it: it pages (`crash-loop-rollback`) and nothing more.
    pub crash_rollback_at: Option<i64>,
    /// The signed and verified boot rows of this node: the only input of "does the boot explain the node's
    /// silence" ([`BootProofs`], X-AR2-A2). No row is signed yet, so the watcher leaves them none and a stuck boot
    /// pages beside `node-down`.
    pub proofs: BootProofs,
    /// The node's newest `tls_expired` event.
    pub tls_expired_at: Option<i64>,
    /// When the node's own certificate (`tls_node_certs`) ends; none before its first one.
    pub own_cert_until: Option<i64>,
    /// The node's renewal (`acme_orders`) failed, or has not reached the CA or the DNS API for
    /// [`RENEWAL_FAILING_ATTEMPTS`] ticks in a row.
    pub cert_renewal_failing: bool,
    /// The node's newest `piece_lost` event.
    pub piece_lost_at: Option<i64>,
    /// The node's newest `map_refused` event: it refused a forged, older or forked cluster map.
    pub map_refused_at: Option<i64>,
    /// The node's newest `pg_at_risk` event: a placement group it acts for stayed at 4 of 6
    /// shards (or fewer) for more than an hour; the node repeats it daily while that lasts.
    pub pg_at_risk_at: Option<i64>,
    /// The node's newest `disk_attention` event: a data disk needs the operator (it should
    /// drain, is safe to pull, failed its burn-in, runs hot, or the map lets in a disk the node
    /// never burned in).
    pub disk_attention_at: Option<i64>,
    /// The node's newest `disks_server_wide` event: one symptom on most of its data disks at
    /// once, which the node pages instead of draining them (repeated daily while it lasts).
    pub disks_server_wide_at: Option<i64>,
    /// The node's newest `meta_corrupt` event: a copy of its metadata group's files is damaged
    /// or was left out.
    pub meta_corrupt_at: Option<i64>,
    /// The node's newest `disks_missing` event: the map names its data disks and none of them is
    /// mounted, so it serves no shard (repeated every 12 hours while it lasts).
    pub disks_missing_at: Option<i64>,
    /// The node's newest `offsite_lag` event: the off-site copy is more than an hour behind.
    pub offsite_lag_at: Option<i64>,
    /// The node's newest `offsite_missing` event: it leads its metadata group and has no off-site
    /// copy configured at all, so a lost server loses everything.
    pub offsite_missing_at: Option<i64>,
    /// The node's newest `offsite_gap` event: the copy's audit found objects the target lost or
    /// damaged.
    pub offsite_gap_at: Option<i64>,
    /// The node's newest `offsite_unreadable` event: versions the copier set aside have waited for
    /// hours, so the copy lacks them. When the control database took it, by its own clock
    /// (`watcher::SEEN_AT`), never the node's.
    pub offsite_unreadable_at: Option<crate::units::UnixSecs<crate::units::DbClock>>,
    /// The node's newest `offsite_purge_burst` event: more purged versions wait to leave the
    /// copy than the node allows. When the control database took it, by its own clock.
    pub offsite_purge_burst_at: Option<crate::units::UnixSecs<crate::units::DbClock>>,
    /// The node's newest `schema_behind` event: the control database lacks a table or column its
    /// release reads, so the work that reads it waits (X-AR3-N6). When the control database took it,
    /// by its own clock.
    pub schema_behind_at: Option<crate::units::UnixSecs<crate::units::DbClock>>,
    /// The node's newest `offsite_snapshot_stale` event: the copy's newest snapshot is older than a
    /// restore may call whole while the node applies entries (X-DELTA-NODE5-12). When the control
    /// database took it, by its own clock.
    pub offsite_snapshot_stale_at: Option<crate::units::UnixSecs<crate::units::DbClock>>,
    /// The node's newest `restore_altered` event: its restore loop found a request row that does not verify,
    /// a node token's write or edit (X-DELTA-OFFSITE4-7). When the control database took it, by its own clock.
    pub restore_altered_at: Option<crate::units::UnixSecs<crate::units::DbClock>>,
    /// The node's newest `operator_orders` event: the leader of the metadata group found a row that the operator did not sign, an order that was
    /// not carried out, or many that take something away.
    pub operator_orders_at: Option<i64>,
    /// The node's newest `events_dropped` event.
    pub events_dropped_at: Option<i64>,
    /// The node's newest `tls_pin` event: a far end it pins (Turso, an encrypted DNS server)
    /// showed a certificate under none of its roots.
    pub tls_pin_at: Option<i64>,
    /// The node's newest `disk_full` event at error level: the disk of its metadata group is full
    /// (a data disk's is a warning: new shards go to the other disks).
    pub meta_disk_full_at: Option<i64>,
    /// When the boot's dropped log lines last grew ([`advance_marks`]).
    pub logs_dropped_at: Option<i64>,
    /// When the node's missing pieces last went down, or first appeared ([`advance_marks`]).
    pub repair_progress_at: Option<i64>,
}

impl NodeFacts {
    /// Registered less than [`NEVER_REPORTED_SECS`] ago and no heartbeat yet: still booting for the
    /// first time. No failure of its block and no member of its stripe; `node-down` waits the same
    /// hour (REVIEW28 P2-14: one `server add` was a false `block-down` until the server reported).
    pub fn joining(&self, now: crate::units::UnixSecs) -> bool {
        self.heartbeat_age(now).is_none()
            && self
                .registered_ago(crate::units::UnixSecs::<crate::units::WorkerClock>::new(
                    now.get(),
                ))
                .get()
                <= NEVER_REPORTED_SECS.get()
    }

    /// How long ago azctl registered the node, by the Worker's `now` against the operator's stamp
    /// (`nodes.created_at`): the two clocks differ by the operator's clock error, which the spans this is
    /// judged against (an hour for [`NodeFacts::joining`], a day for the canary's first round) swallow. Nothing
    /// finer may read it. A stamp ahead of `now` is no age at all (zero).
    pub fn registered_ago(
        &self,
        now: crate::units::UnixSecs<crate::units::WorkerClock>,
    ) -> crate::units::Secs {
        crate::units::Secs::new(
            u64::try_from(now.get().saturating_sub(self.created_at.get())).unwrap_or(0),
        )
    }

    /// Seconds since the heartbeat; none if the node never sent one. On the control database's
    /// clock when the heartbeat carries `received_at` (ARCH27 K8-9: a node 700 s behind paged
    /// node-down while it reported); else the node's stamp against `now`.
    pub fn heartbeat_age(&self, now: crate::units::UnixSecs) -> Option<i64> {
        let now = now.get();
        match self.heard_age {
            Some(age) => Some(age.to_i64()),
            None => self.reported_at.map(|t| now.saturating_sub(t)),
        }
    }

    /// Whether the node's clock is off: by more than [`CLOCK_AHEAD_SECS`] either way from the
    /// control database's at its last heartbeat; a node without `received_at` only when its
    /// stamp is that far ahead of `now` (a clock behind cannot be told from silence there).
    pub fn clock_off(&self, now: crate::units::UnixSecs) -> bool {
        let now = now.get();
        match self.clock_offset {
            Some(offset) => offset.unsigned_abs() > CLOCK_AHEAD_SECS.to_i64().unsigned_abs(),
            None => self
                .reported_at
                .is_some_and(|t| t.saturating_sub(now) > CLOCK_AHEAD_SECS.to_i64()),
        }
    }
}

/// A `node_boot` row: how far a boot got.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BootFacts {
    /// The boot's id: the dropped-lines mark starts again at zero for a new one. Never in a notice.
    pub boot_id: String,
    /// When the boot started; `boot-stuck` and `upgrade-stuck` count from it.
    pub started_at: i64,
    /// When the boot last moved a phase; a hand-over boot that stopped counts from it.
    pub updated_at: i64,
    /// `kernel` | `net` | `time` | `disks` | `s3d-started` | `serving` | `stopping`.
    pub phase: String,
    /// The release the boot runs; a `rollback:` of this same release is a crash loop. Never in a notice.
    pub release: String,
    /// None, or an [`UpgradeMark`]'s text: `pending:<v>`, `handover:<v>`, `rollback:<v>`, `promoted:<v>`.
    pub upgrade: Option<String>,
    /// Whether this boot set its clock (or runs without SNTP).
    pub clock_ok: bool,
    /// The log lines this boot dropped so far.
    pub dropped: i64,
}

/// The control plane's own state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServiceFacts {
    /// The token server's error events of the last [`SERVER_ERRORS_SECS`]; none when the count could not be
    /// read (a count nobody read is no "no errors": the class is blind, [`Facts::blind`]).
    pub server_errors: Option<i64>,
    /// When the token server's hourly upkeep last ran (its `service_status` row).
    pub token_server_tick_at: Option<i64>,
    /// When the token server's Turso token ends.
    pub token_server_token_until: Option<i64>,
    /// When the watcher's own Turso token ends.
    pub watcher_token_until: Option<i64>,
    /// When the storage canary last finished a round (`canary_runs`); none before its first.
    pub canary_at: Option<i64>,
    /// When the newest canary round that found damage ran.
    pub canary_failed_at: Option<i64>,
    /// The token server's capacity status (`capacity_status`); none before it wrote one.
    pub capacity: Option<CapacityFacts>,
    /// Unexpired certificates for our names in the CT logs that we did not issue (`ct_certs`
    /// with `known = 0`); none when the count could not be read.
    pub ct_unknown: Option<i64>,
    /// SEPA returns and chargebacks of the last [`REVERSALS_WINDOW_SECS`] nobody decided on
    /// (`payment_events` without an action); none when the count could not be read.
    pub open_reversals: Option<i64>,
    /// Late payments nobody has answered with a refund (`payment_events` of an action that says the
    /// money arrived after its checkout closed, [`crate::payment_events::unhandled_late_stmt`]);
    /// none when the count could not be read: that is no evidence of none, so the class is blind
    /// ([`Facts::blind`]) and an open page stays.
    pub late_payments: Option<i64>,
    /// The day the OLDEST unanswered late payment was booked (the payment side's own stamp: the Worker's clock);
    /// none when no count was read or none waits. The notice says how long it has waited (X-DELTA-NODE6-9).
    pub late_oldest: Option<crate::units::UnixSecs<crate::units::WorkerClock>>,
    /// The id of the NEWEST unanswered late payment: it rises with each one booked, so a run that sees a higher
    /// one than the last run's ([`advance_marks`]) knows a new late payment came; none as for `late_oldest`.
    pub late_newest: Option<i64>,
    /// A late payment was booked since the last run ([`advance_marks`], X-DELTA-NODE6-9): a page of the
    /// class that was told already is told again with the new count.
    pub late_newer: bool,
    /// When the control database last went off site (the newest info `backup_export` event of an
    /// export node, [`crate::watcher::turso_export_at`]); 0 when none is on record, none while no
    /// node is named to export it.
    pub turso_export_at: Option<i64>,
    /// When azctl last made access to a customer's bucket in live (`creds`, `key create`): the
    /// newest `operator_credential` event of the control plane.
    pub operator_credential_at: Option<i64>,
    /// When the token server's tick last found restore requests older than the restore reach that nobody reported on: the newest
    /// `restore_unreported` event of the control plane (ARCH29 9.11.5, R14).
    pub restore_unreported_at: Option<crate::units::UnixSecs<crate::units::WorkerClock>>,
    /// When the newest `daily-report` notice was delivered (the watcher's own notice of the day).
    pub daily_report_at: Option<i64>,
    /// This run's outside-in probe of the token server's address: answered or not; none when
    /// not probed (M40).
    pub token_probe: Option<bool>,
    /// Since when the token server's address has not answered ([`advance_marks`]).
    pub token_unreachable_since: Option<i64>,
}

/// The daily report's notice goes out once a day from this second of the day (07:00 UTC,
/// ENTERPRISE27 n19): before, only `azctl report --discord` sent it, by hand.
pub const DAILY_REPORT_SECS_OF_DAY: i64 = 7 * 3600;

/// How far back an undecided SEPA return or chargeback pages the operator.
pub const REVERSALS_WINDOW_SECS: Secs = Secs::hours(30 * 24);

/// What the token server's capacity status says (its tick writes it every 5 minutes).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CapacityFacts {
    /// When it was written; a status older than [`CAPACITY_STATUS_STALE_SECS`] says nothing.
    pub at: i64,
    /// The sold quota passed the ladder's growth alert.
    pub growth: bool,
    /// A watched tier's fill passed its alert.
    pub fill: bool,
    /// Tiers of the active ladder that are not sold now.
    pub closed: i64,
}

/// A capacity status this old is not believed (a stopped tick has its own alert).
pub const CAPACITY_STATUS_STALE_SECS: crate::units::Secs = crate::units::Secs::new(86_400);

impl Facts {
    /// The classes this run could not look at: their facts came back unread, and an unread fact is no
    /// evidence that the condition is gone. A page of such a class stays exactly as it is
    /// ([`keep_unread`]): never resolved on a value nobody read, never opened on one either.
    pub fn blind(&self) -> Vec<Class> {
        let s = &self.service;
        [
            (s.server_errors, Class::TokenServerErrors),
            (s.ct_unknown, Class::CertUnknown),
            (s.open_reversals, Class::PaymentReversal),
            (s.late_payments, Class::LatePayment),
        ]
        .into_iter()
        .filter(|(count, _)| count.is_none())
        .map(|(_, class)| class)
        .collect()
    }

    /// Every block's health for the block rules: the servers that count as members of it. A server registered
    /// less than an hour ago that has not reported yet is none (P2-14: a `server add` is no failure of its block);
    /// the status page lists it all the same ([`Facts::status_health`]).
    pub fn health(&self) -> Vec<BlockHealth> {
        self.block_health(false)
    }

    /// Every block's health for the status page: as [`Facts::health`], with the servers that are still joining
    /// listed (`joining: true`, no heartbeat), so that a `server add` does not vanish from `status.json`'s `nodes`
    /// for the hour (X-AR6-f69c344c-4). The verdicts count none of them ([`BlockHealth::counted`]).
    pub fn status_health(&self) -> Vec<BlockHealth> {
        self.block_health(true)
    }

    fn block_health(&self, with_joining: bool) -> Vec<BlockHealth> {
        let now = self.now;
        self.blocks
            .iter()
            .map(|b| BlockHealth {
                block_id: b.id,
                name: b.name.clone(),
                k: b.k,
                m: b.m,
                nodes: self
                    .nodes
                    .iter()
                    .filter(|n| n.block_id == b.id)
                    .map(|n| (n, n.joining(crate::units::UnixSecs::new(now))))
                    // a server that has not reported yet is no failure of its block (P2-14)
                    .filter(|(_, joining)| with_joining || !joining)
                    .map(|(n, joining)| NodeHealth {
                        node_id: n.id,
                        name: n.name.clone(),
                        heartbeat_age: n.heartbeat_age(crate::units::UnixSecs::new(now)),
                        ready: n.ready,
                        // the status documents' numbers: unknown is [`crate::control::MISSING_UNKNOWN`]
                        // (a node that reports no groups has no placed storage: none are short)
                        missing_pieces: wire(n.missing_pieces, crate::control::MISSING_UNKNOWN),
                        pg_short_groups: wire(n.pg_short_groups, 0),
                        failed_disks: if n.placed_storage { 0 } else { n.failed_disks },
                        smart_warning_disks: n.smart_warning_disks,
                        cert_expired: n.tls_expired_at.is_some_and(|t| {
                            now.saturating_sub(t) < TLS_EXPIRED_WINDOW_SECS.to_i64()
                        }),
                        joining,
                    })
                    .collect(),
            })
            .collect()
    }
}

/// A count as the status documents carry it: the number, [`crate::control::MISSING_UNKNOWN`] when the node
/// could not read it, `not_reported` when it reported none.
fn wire(count: crate::control::Count, not_reported: i64) -> i64 {
    use crate::control::Count;
    match count {
        Count::Known(n) => i64::try_from(n).unwrap_or(i64::MAX),
        Count::Unreadable => crate::control::MISSING_UNKNOWN,
        Count::NotReported => not_reported,
    }
}

/// A counter the watcher remembers between runs (`alert_marks`): what it was and when it last
/// moved the way a rule cares about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mark {
    /// `dropped:n<node>`, `repair:n<node>`, `more`.
    pub key: String,
    /// The boot the dropped-lines count belongs to (a new boot starts at zero).
    pub tag: String,
    /// The counter as the last run saw it.
    pub value: i64,
    /// When the counter last moved the way its rule cares about (grew, or went down).
    pub at: i64,
}

/// The key prefix of a node's dropped-lines mark.
pub const DROPPED_MARK: &str = "dropped:n";
/// The key prefix of a node's missing-pieces mark.
pub const REPAIR_MARK: &str = "repair:n";
/// The key of the mark that remembers the last [`Class::More`] notice.
pub const MORE_MARK: &str = "more";
/// The key prefix of a block's outside-in probe mark (`probe:b<block>`): since when its address
/// has not answered (ENTERPRISE27 M40).
pub const PROBE_MARK: &str = "probe:b";
/// The key of the token server's outside-in probe mark (M40).
pub const TOKEN_PROBE_MARK: &str = "probe:token";
/// The key of the mark that remembers the newest unanswered late payment the last run saw (its event id, the
/// mark's `value`): a higher one is a late payment booked since, and tells the open page again (X-DELTA-NODE6-9).
pub const LATE_MARK: &str = "late-payment";
/// A block address that has not answered the watcher this long pages (`endpoint-unreachable`):
/// two runs in a row of the 5-minute cron, so one lost request pages nobody.
pub const PROBE_FAIL_SECS: crate::units::Secs = crate::units::Secs::mins(4);

/// The marks after this run, and the times they give `facts`' nodes (`logs_dropped_at`,
/// `repair_progress_at`). Marks of other keys pass through.
pub fn advance_marks(facts: &mut Facts, marks: &[Mark]) -> Vec<Mark> {
    let now = facts.now;
    let find = |key: &str| marks.iter().find(|m| m.key == key);
    let mut out: Vec<Mark> = marks
        .iter()
        .filter(|m| {
            !m.key.starts_with(DROPPED_MARK)
                && !m.key.starts_with(REPAIR_MARK)
                && !m.key.starts_with(PROBE_MARK)
                && m.key != TOKEN_PROBE_MARK
                && m.key != LATE_MARK
        })
        .cloned()
        .collect();
    // X-DELTA-NODE6-9: the newest late payment this run sees against the last run's: a higher id is a late
    // payment booked since, however the count moved meanwhile (one answered, one booked: the count is the
    // same). A count nobody read says nothing (the mark stays as it was); none waiting forgets the mark.
    let late_prev = find(LATE_MARK);
    match (facts.service.late_payments, facts.service.late_newest) {
        (Some(n), Some(newest)) if n > 0 => {
            let rose = late_prev.is_some_and(|p| newest > p.value);
            facts.service.late_newer = rose;
            out.push(Mark {
                key: LATE_MARK.to_string(),
                tag: String::new(),
                value: newest,
                at: if rose {
                    now
                } else {
                    late_prev.map_or(now, |p| p.at)
                },
            });
        }
        (None, _) => out.extend(late_prev.cloned()),
        (Some(_), _) => {}
    }
    // the outside-in probes (M40): since when one fails; an answer ends it, no probe keeps it
    let mut probed = |key: String, probe: Option<bool>| -> Option<i64> {
        let prev = find(&key);
        let since = match probe {
            Some(true) => None,
            Some(false) => Some(prev.map_or(now, |p| p.at)),
            None => prev.map(|p| p.at),
        };
        if let Some(at) = since {
            out.push(Mark {
                key,
                tag: String::new(),
                value: 0,
                at,
            });
        }
        since
    };
    for b in facts.blocks.iter_mut() {
        b.unreachable_since = probed(format!("{PROBE_MARK}{}", b.id), b.probe);
    }
    facts.service.token_unreachable_since =
        probed(TOKEN_PROBE_MARK.to_string(), facts.service.token_probe);
    for n in facts.nodes.iter_mut() {
        // the boot's dropped log lines only ever grow within a boot; growth since the last run is
        // a fresh drop, and the first look at a node only remembers its count
        let key = format!("{DROPPED_MARK}{}", n.id);
        let prev = find(&key);
        match &n.boot {
            Some(b) => {
                let grew = match prev {
                    None => false,
                    Some(p) if p.tag == b.boot_id => b.dropped > p.value,
                    Some(_) => b.dropped > 0,
                };
                let at = if grew {
                    now
                } else {
                    prev.map(|p| p.at).unwrap_or(0)
                };
                out.push(Mark {
                    key,
                    tag: b.boot_id.clone(),
                    value: b.dropped,
                    at,
                });
                n.logs_dropped_at = Some(at).filter(|t| *t > 0);
            }
            None => {
                if let Some(p) = prev {
                    out.push(p.clone());
                    n.logs_dropped_at = Some(p.at).filter(|t| *t > 0);
                }
            }
        }
        // the repair's work left: it made progress when it went down; more of it (a new
        // failure) is no progress
        let key = format!("{REPAIR_MARK}{}", n.id);
        match crate::control::repair_of(n.missing_pieces, n.pg_short_groups) {
            crate::control::Count::Known(left) if left > 0 => {
                let left = i64::try_from(left).unwrap_or(i64::MAX);
                let at = match find(&key) {
                    Some(p) if left >= p.value => p.at,
                    _ => now,
                };
                out.push(Mark {
                    key,
                    tag: String::new(),
                    value: left,
                    at,
                });
                n.repair_progress_at = Some(at);
            }
            crate::control::Count::Known(_) => n.repair_progress_at = None,
            // a count nobody read says neither that repair made progress nor that it finished: the
            // mark stays as it was, and no page stands on it ([`node_alerts`])
            crate::control::Count::NotReported | crate::control::Count::Unreadable => {
                n.repair_progress_at = find(&key).map(|p| p.at);
                if let Some(p) = find(&key) {
                    out.push(p.clone());
                }
            }
        }
    }
    out
}

/// What a [`Problem`] means to the dead-man switch (X-DELTA-NODE6-1). The one rule: `/fail` means the
/// watcher is blind; a node that is down is a PAGE, never a `/fail`.
///
/// healthchecks.io puts a check down on its first `/fail` and notifies on that change of state only: a
/// `/fail` that stands for as long as one node stays dead (a node that died while booting, a node on a
/// release without a count, a page of a class a rolled-back build does not know) can no longer be told
/// from a watcher that died (Worker deleted, cron stopped, Turso refuses its token), the fault the
/// switch exists for, and every node that fails after it would go unpaged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProblemKind {
    /// The watcher could not look: a table or a column its rules read is missing or answered nothing,
    /// its own bookkeeping could not be written, a row it stands a rule on does not read. The
    /// dead-man switch hears `/fail` ([`crate::watcher::Outcome::healthy`]).
    Blind,
    /// A state a working cluster stays in for days, which the watcher sees and pages by other means (a
    /// silent node is `node-down`) or which only says that a node or a row is of another release: a
    /// boot row nothing vouches for, a node that reports no count, a conditions text of a node that does
    /// not read (the node's own word: any node token can write it), a mute or a silence of a newer azctl. A line in
    /// the Worker's log and in `azctl watch`, never a `/fail`.
    Note,
}

impl std::fmt::Display for ProblemKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ProblemKind::Blind => "blind",
            ProblemKind::Note => "note",
        })
    }
}

/// One thing a watcher run could not look at or could not believe (REVIEW28 X-AR3-ND4): typed, so
/// nothing downstream sorts it by its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The table whose READ failed (a table or a column an older database lacks): the run leaves a write
    /// to the same table out. None for a problem that is not that (a row it cannot read, a rule that is blind).
    pub table: Option<&'static str>,
    /// Whether the dead-man switch hears it ([`ProblemKind`]).
    pub kind: ProblemKind,
    /// What the operator reads.
    pub text: String,
}

impl Problem {
    /// The watcher could not look, and it is not a table's read ([`ProblemKind::Blind`]).
    pub fn blind(text: impl Into<String>) -> Problem {
        Problem {
            table: None,
            kind: ProblemKind::Blind,
            text: text.into(),
        }
    }

    /// A state of the cluster or of one row that the watcher says and does not fail on
    /// ([`ProblemKind::Note`]).
    pub fn note(text: impl Into<String>) -> Problem {
        Problem {
            table: None,
            kind: ProblemKind::Note,
            text: text.into(),
        }
    }

    /// The read of `table` failed or came back unusable: the watcher could not look
    /// ([`ProblemKind::Blind`]).
    pub fn of(table: &'static str, text: impl Into<String>) -> Problem {
        Problem {
            table: Some(table),
            kind: ProblemKind::Blind,
            text: text.into(),
        }
    }

    /// Whether the dead-man switch hears this problem as "failed".
    pub fn is_blind(&self) -> bool {
        self.kind == ProblemKind::Blind
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

/// What a run's rules found: the alerts that hold, and the boot rows they would have believed had a
/// node signed them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evaluation {
    /// Every alert that holds, one covering another where a single incident would otherwise notify twice.
    pub alerts: Vec<Alert>,
    /// The silent nodes whose own boot rows say their silence is the boot's doing, and no signature backs
    /// the row (X-AR2-A2): `node-down` pages for them all the same, and each is a problem of the run.
    pub ignored: Vec<IgnoredBoot>,
    /// The reporting nodes whose repair counts are not known (not reported, or unreadable): `repair-stuck`
    /// is blind for them (X-AR3-ND2), and a count nobody read is no "0 missing".
    pub unknown_repair: Vec<UnknownRepair>,
    /// The reporting nodes whose heartbeat carries no list of failed disks: `disk-failed` is blind for them
    /// (X-AR3-ND2), and the run says so.
    pub unreported_disks: Vec<i64>,
    /// `(node, proof of)`: a boot proof that names another node than the one whose facts hold it. It counts as
    /// none, and the run says so: whoever built the facts paired a proof with the wrong node (X-DELTA-NODE6-6).
    pub foreign_proofs: Vec<(i64, u64)>,
    /// The nodes whose facts hold a boot proof of ANOTHER boot than the newest boot row they hold (or of a boot when they
    /// hold no row): a genuine older row of the node verifies, and says nothing of today's silence. It counts as none, and
    /// the run says so (X-DELTA-NODE8-5).
    pub stale_proofs: Vec<i64>,
}

/// A reporting node whose repair counts are unknown ([`Evaluation::unknown_repair`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownRepair {
    pub node: i64,
    /// [`crate::control::Count::NotReported`] or [`crate::control::Count::Unreadable`].
    pub count: crate::control::Count,
}

/// What a node's rules could not believe or see ([`node_alerts`]'s second answer).
#[derive(Default)]
struct NodeNotes {
    ignored_boot: Option<IgnoredBoot>,
    unknown_repair: Option<crate::control::Count>,
    unreported_disks: bool,
    /// The nodes whose proofs sit in this node's facts ([`Evaluation::foreign_proofs`]).
    foreign_proofs: Vec<u64>,
    /// The node's boot proof names another boot than its newest row ([`Evaluation::stale_proofs`]).
    stale_proof: bool,
}

impl Evaluation {
    /// The run's problems that come of this evaluation, in words: one line per ignored boot row, per
    /// node whose repair counts are unknown and per node without a list of failed disks. Every one is a
    /// [`ProblemKind::Note`] (X-DELTA-NODE6-1): each is a state of a node, which stays for as long as the
    /// node is dead or on an older release, and a node that is down is a page, never a `/fail`.
    pub fn problems(&self) -> Vec<Problem> {
        let repair = self.unknown_repair.iter().map(|u| {
            Problem::note(match u.count {
                crate::control::Count::Unreadable => format!(
                    "node {}: it could not read its missing pieces: its repair-stuck rule is blind",
                    u.node
                ),
                crate::control::Count::NotReported | crate::control::Count::Known(_) => format!(
                    "node {}: it reports no missing-pieces count: its repair-stuck rule is blind",
                    u.node
                ),
            })
        });
        self.ignored
            .iter()
            .map(|i| {
                Problem::note(format!(
                    "unsigned boot row ignored for node {}: it says {}; nothing vouches for it, so the silence is paged as node-down",
                    i.node,
                    i.shapes
                        .iter()
                        .map(|s| s.describe())
                        .collect::<Vec<_>>()
                        .join(" and ")
                ))
            })
            .chain(repair)
            .chain(self.unreported_disks.iter().map(|node| {
                Problem::note(format!(
                    "node {node}: it reports no list of failed disks: its disk-failed rule is blind"
                ))
            }))
            // a watcher that pairs a proof with the wrong node is not looking right: blind
            .chain(self.foreign_proofs.iter().map(|(node, of)| {
                Problem::blind(format!(
                    "node {node}: its facts hold the boot proof of node {of}: it counts as none, and nothing of this node's silence is explained by it (the facts were built wrong)"
                ))
            }))
            // a proof of an older boot of the node: it verifies, and it is the node's word about ANOTHER boot
            .chain(self.stale_proofs.iter().map(|node| {
                Problem::blind(format!(
                    "node {node}: its facts hold a boot proof that names another boot than their newest boot row: it counts as none, and nothing of this node's silence is explained by it (the proof is of an older boot, or the facts were built wrong)"
                ))
            }))
            .collect()
    }
}

/// A silent node whose unsigned boot rows claim to explain its silence ([`Evaluation::ignored`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoredBoot {
    pub node: i64,
    pub shapes: Vec<BootShape>,
}

/// Every alert that holds in `facts`, one covering another where a single incident would
/// otherwise notify twice.
pub fn evaluate(facts: &Facts) -> Vec<Alert> {
    evaluate_all(facts).alerts
}

/// [`evaluate`] and what it could not believe ([`Evaluation`]).
pub fn evaluate_all(facts: &Facts) -> Evaluation {
    let down_secs = if facts.down_secs > Secs::ZERO {
        facts.down_secs
    } else {
        HEARTBEAT_DOWN_SECS
    };
    let health = facts.health();
    let mut out: Vec<Alert> = Vec::new();
    let mut blocks_down: Vec<i64> = Vec::new();
    for b in &facts.blocks {
        if let Some(h) = health.iter().find(|h| h.block_id == b.id) {
            let v = paging::assess_with(h, down_secs);
            // the verdict's own class: `status.json`, `azctl status` and this pager read one decision
            if let Some(class) = v.class {
                if class == Class::BlockDown {
                    blocks_down.push(b.id);
                }
                out.push(Alert::of_block(class, b.id));
            }
        }
        // a block that is down explains why its address does not answer (M40): one notice
        let down = blocks_down.contains(&b.id);
        out.extend(
            block_alerts(facts, b)
                .into_iter()
                .filter(|a| !(down && a.class == Class::EndpointUnreachable)),
        );
    }
    let mut ignored = Vec::new();
    let mut unknown_repair = Vec::new();
    let mut unreported_disks = Vec::new();
    let mut foreign_proofs = Vec::new();
    let mut stale_proofs = Vec::new();
    for n in &facts.nodes {
        let (alerts, notes) = node_alerts(facts, n, blocks_down.contains(&n.block_id));
        out.extend(alerts);
        ignored.extend(notes.ignored_boot);
        foreign_proofs.extend(notes.foreign_proofs.into_iter().map(|of| (n.id, of)));
        if notes.stale_proof {
            stale_proofs.push(n.id);
        }
        if notes.unreported_disks {
            unreported_disks.push(n.id);
        }
        unknown_repair.extend(
            notes
                .unknown_repair
                .map(|count| UnknownRepair { node: n.id, count }),
        );
    }
    out.extend(service_alerts(facts));
    out.sort();
    out.dedup();
    Evaluation {
        alerts: out,
        ignored,
        unknown_repair,
        unreported_disks,
        foreign_proofs,
        stale_proofs,
    }
}

/// The `node_boot.phase` of a boot whose s3d answers its health check (init writes it).
pub const PHASE_SERVING: &str = "serving";
/// The `node_boot.phase` of a boot that is shutting down, restarting or handing over.
pub const PHASE_STOPPING: &str = "stopping";

/// A block's certificate, its sealed secrets and its placement.
fn block_alerts(f: &Facts, b: &BlockFacts) -> Vec<Alert> {
    let now = f.now;
    let mut out = Vec::new();
    // a node that serves an expired certificate pages its block whatever tls_certs says
    let served_expired = f.nodes.iter().any(|n| {
        n.block_id == b.id
            && n.tls_expired_at
                .is_some_and(|t| now.saturating_sub(t) < TLS_EXPIRED_WINDOW_SECS.to_i64())
    });
    let left = b.cert_not_after.map(|t| t.saturating_sub(now));
    if served_expired || left.is_some_and(|l| l <= 0) {
        out.push(Alert::of_block(Class::CertExpired, b.id));
    } else if left.is_some_and(|l| l < CERT_WARN_SECS.to_i64()) {
        out.push(Alert::of_block(Class::CertExpiring, b.id));
    }
    // credentials of an epoch verify only with its sealed block secret
    let current = crate::creds::epoch_of(now);
    let next = current.saturating_add(1);
    let (_, current_end) = crate::creds::epoch_window(current);
    let missing_now = !b.sealed_epochs.contains(&current);
    let missing_next = !b.sealed_epochs.contains(&next)
        && current_end.saturating_sub(now) < EPOCH_WARN_SECS.to_i64();
    if missing_now || missing_next {
        out.push(Alert::of_block(Class::SecretsEnding, b.id));
    }
    // a datacenter that is away already (a node of the block that reports goes around it):
    // losing one more would leave the block unreadable (STORAGE-TESTS dc-down-substitutes)
    let down_after = NODE_DOWN_SECS.max(f.down_secs);
    let reporting = |n: &NodeFacts| {
        let age = n.heartbeat_age(crate::units::UnixSecs::new(now));
        n.block_id == b.id && !crate::watcher::is_silent(age, down_after)
    };
    let away = f
        .nodes
        .iter()
        .any(|n| reporting(n) && n.conditions.dc_away_since.is_some());
    if b.survives_dc_loss == Some(false) || away {
        out.push(Alert::of_block(Class::DcLoss, b.id));
    }
    // a datacenter counted down by a node of the block, or a short while ago: the errors and the
    // slowness the customers meet meanwhile are that outage (writes wait for the datacenter, then go
    // around it, reads rebuild from four shards), and `dc-loss` is its one page
    let outage = f.nodes.iter().any(|n| {
        reporting(n)
            && (n.conditions.dc_away_since.is_some()
                || n.conditions.dc_down_ago.is_some_and(|ago| {
                    // its span at the report plus the report's age on the database's clock
                    let report = n
                        .heartbeat_age(crate::units::UnixSecs::new(now))
                        .unwrap_or(0)
                        .max(0);
                    ago.to_i64().saturating_add(report) < DC_COVER_SECS.to_i64()
                }))
    });
    // a bucket move left unfinished: its sweep pending here, or its freeze holding writes here
    let lasted = |t: Option<i64>, secs: i64| t.is_some_and(|t| now.saturating_sub(t) >= secs);
    if lasted(b.move_sweep_pending_since, MOVE_SWEEP_GRACE_SECS.to_i64()) {
        out.push(Alert::of_block(Class::MoveSweepPending, b.id));
    }
    if lasted(b.move_frozen_since, MOVE_FROZEN_SECS.to_i64()) {
        out.push(Alert::of_block(Class::MoveFrozen, b.id));
    }
    // what the block's customers see (M39): server errors, and every sample slow
    if !outage && b.s3.is_some_and(|w| w.failing()) {
        out.push(Alert::of_block(Class::S3Errors, b.id));
    }
    if !outage && b.s3.is_some_and(|w| w.slow()) {
        out.push(Alert::of_block(Class::S3Latency, b.id));
    }
    // its address from the internet (M40), after two failed runs in a row
    if lasted(b.unreachable_since, PROBE_FAIL_SECS.to_i64()) {
        out.push(Alert::of_block(Class::EndpointUnreachable, b.id));
    }
    out
}

/// A way a node's boot rows say its silence is the boot's doing: the four shapes of `node_boot` that
/// covered `node-down` before X-AR2-A2 (the row any node token can write).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootShape {
    /// A boot of the last day rolled its own release back (a crash loop): for one boot-stuck window after
    /// it, and for as long as that boot is the node's newest. A node that came back on the old release
    /// and fell silent later has another cause (REVIEW28 P2-3).
    CrashLoop,
    /// The newest boot is an update (`pending:`) that does not serve 15 minutes after it started.
    UpdateNotServing,
    /// The newest boot handed over to an update (`handover:`) 15 minutes ago and no newer boot came.
    HandoverNoBoot,
    /// The newest boot (not an update) stopped half way, 15 minutes after it started.
    BootStopped,
}

impl BootShape {
    /// The shape in a sentence's words.
    pub const fn describe(self) -> &'static str {
        match self {
            BootShape::CrashLoop => "a crash-loop rollback",
            BootShape::UpdateNotServing => "an update that did not come up",
            BootShape::HandoverNoBoot => "a hand-over to an update that no boot followed",
            BootShape::BootStopped => "a boot that stopped half way",
        }
    }
}

/// The shapes `boot` (a node's newest boot row) and `crash_at` (its newest crash-looped boot of the last
/// day) make at `now`. One derivation of the four: the `upgrade-stuck` and `boot-stuck` pages read it from
/// the unsigned rows (a page is an alert, which an unsigned row may open), and the suppression of
/// `node-down` reads it from a verified row only ([`explains_silence`]).
fn boot_shapes(
    boot: Option<&BootFacts>,
    crash_at: Option<crate::units::UnixSecs<crate::units::NodeClock>>,
    now: crate::units::UnixSecs<crate::units::WorkerClock>,
) -> Vec<BootShape> {
    let (now, crash_at) = (now.get(), crash_at.map(crate::units::UnixSecs::get));
    let within = |t: Option<i64>, window: i64| t.is_some_and(|t| now.saturating_sub(t) < window);
    let lasted = |t: i64, secs: i64| now.saturating_sub(t) >= secs;
    let crashed = within(crash_at, EVENT_WINDOW_SECS.to_i64());
    let mut shapes = Vec::new();
    // the crash loop explains the node's silence while init may still be rolling back: for one boot-stuck
    // window after the crash-looped boot, and below for as long as that boot is the node's newest
    if within(crash_at, BOOT_STUCK_SECS.to_i64()) {
        shapes.push(BootShape::CrashLoop);
    }
    let Some(b) = boot else {
        return shapes;
    };
    // init's mark of the boot's update, parsed once (REVIEW28 P2-9)
    let mark = b.upgrade.as_deref().and_then(UpgradeMark::parse);
    let serving = b.phase == PHASE_SERVING;
    let stopping = b.phase == PHASE_STOPPING;
    let pending = matches!(mark, Some(UpgradeMark::Pending(_)));
    let handover = matches!(mark, Some(UpgradeMark::Handover(_)));
    if pending && !serving && lasted(b.started_at, BOOT_STUCK_SECS.to_i64()) {
        shapes.push(BootShape::UpdateNotServing);
    }
    if handover && stopping && lasted(b.updated_at, BOOT_STUCK_SECS.to_i64()) {
        shapes.push(BootShape::HandoverNoBoot);
    }
    // init writes `rollback:<its own release>` when that release crash-looped (the boot of the crash
    // loop itself), `rollback:<the new one>` when the old slot came up instead
    let own = matches!(&mark, Some(UpgradeMark::Rollback(v)) if *v == b.release);
    if crashed && own && !shapes.contains(&BootShape::CrashLoop) {
        shapes.push(BootShape::CrashLoop);
    }
    if !pending
        && !handover
        && !serving
        && !stopping
        && lasted(b.started_at, BOOT_STUCK_SECS.to_i64())
    {
        shapes.push(BootShape::BootStopped);
    }
    shapes
}

/// Whether a node's boot explains its silence, so that `node-down` stands back for the boot's own page
/// (X-AR2-A2). Decided from boot rows the node SIGNED and the watcher verified ([`VerifiedBoot`]), never
/// from the rows as any node token could have written them: a node, or whoever holds its token, wrote
/// `pending:`, `handover:`, `rollback:<own release>` or a phase that never reached `serving` for another
/// node and silenced its page for as long as that row stayed its newest. Without a proof this is false:
/// a page is cheaper than a silent dead node.
fn explains_silence(
    newest: Option<&VerifiedBoot>,
    crashed: Option<&VerifiedBoot>,
    now: crate::units::UnixSecs<crate::units::WorkerClock>,
) -> bool {
    let crash_at = crashed
        .map(|c| crate::units::UnixSecs::<crate::units::NodeClock>::new(c.boot().updated_at));
    !boot_shapes(newest.map(VerifiedBoot::boot), crash_at, now).is_empty()
}

/// `proof`, when it was verified for the node `own`: a proof of another node is none here (X-DELTA-NODE6-6).
fn proof_of_node(proof: &Option<VerifiedBoot>, own: Option<u64>) -> Option<&VerifiedBoot> {
    proof.as_ref().filter(|p| Some(p.node_id()) == own)
}

/// A node's boot, its silence, its own conditions, its disks, repair, token and logs.
/// `block_down`: its block cannot serve, which already says the node is down. The second answer: the
/// unsigned boot rows that claim to explain a silence this run pages as `node-down` all the same.
fn node_alerts(f: &Facts, n: &NodeFacts, block_down: bool) -> (Vec<Alert>, NodeNotes) {
    let now = f.now;
    let alert = |class| Alert::of_node(class, n.id, n.block_id);
    let within = |t: Option<i64>, window: i64| t.is_some_and(|t| now.saturating_sub(t) < window);
    let lasted = |t: Option<i64>, secs: i64| t.is_some_and(|t| now.saturating_sub(t) >= secs);
    let mut out = Vec::new();
    let mut unknown_repair = None;
    let mut unreported_disks = false;
    // the boot pages, from the rows as they stand: an unsigned row may open a page, it explains nothing
    let at = crate::units::UnixSecs::<crate::units::WorkerClock>::new(now);
    let claims = boot_shapes(
        n.boot.as_ref(),
        n.crash_rollback_at
            .map(crate::units::UnixSecs::<crate::units::NodeClock>::new),
        at,
    );
    let crashed = within(n.crash_rollback_at, EVENT_WINDOW_SECS.to_i64());
    if crashed {
        out.push(alert(Class::CrashLoopRollback));
    }
    if let Some(b) = &n.boot {
        if claims.contains(&BootShape::UpdateNotServing)
            || claims.contains(&BootShape::HandoverNoBoot)
        {
            out.push(alert(Class::UpgradeStuck));
        }
        // init writes `rollback:<its own release>` when that release crash-looped (the boot of
        // the crash loop itself), `rollback:<the new one>` when the old slot came up instead
        let mark = b.upgrade.as_deref().and_then(UpgradeMark::parse);
        let rollback = match &mark {
            Some(UpgradeMark::Rollback(v)) => Some(v.as_str()),
            _ => None,
        };
        let own = rollback == Some(b.release.as_str());
        if rollback.is_some() && !own && !crashed {
            out.push(alert(Class::UpgradeRolledBack));
        }
        if claims.contains(&BootShape::BootStopped) {
            out.push(alert(Class::BootStuck));
        }
    }
    let age = n.heartbeat_age(crate::units::UnixSecs::new(now));
    let down_after = NODE_DOWN_SECS.max(f.down_secs);
    // one that joins has not reported yet, and that is no silence
    let silent =
        crate::watcher::is_silent(age, down_after) && !n.joining(crate::units::UnixSecs::new(now));
    // a proof explains the silence of the node it was verified for and of no other (X-DELTA-NODE6-6): one that names
    // another node counts as none here, and the run says so
    let own = u64::try_from(n.id).ok();
    let foreign_proofs: Vec<u64> = [&n.proofs.boot, &n.proofs.crash]
        .into_iter()
        .filter_map(|p| p.as_ref())
        .map(VerifiedBoot::node_id)
        .filter(|of| Some(*of) != own)
        .collect();
    // the proof of the newest boot row stands for THAT row (X-DELTA-NODE8-5): a genuine older row of the node verifies under
    // its key and is the node's word about another boot. A proof whose boot is not the row's counts as none, and the run
    // says so. (Not the freshness of the row against the node's live boot: that is X-AR2-A2b's. The crash proof names the
    // crash-looped boot, which is not the newest, and is judged by its time, `boot_shapes`.)
    let row_boot = n.boot.as_ref().map(|b| b.boot_id.as_str());
    let boot_proof = proof_of_node(&n.proofs.boot, own);
    let stale_proof = boot_proof.is_some_and(|p| Some(p.boot().boot_id.as_str()) != row_boot);
    let explained = explains_silence(
        boot_proof.filter(|_| !stale_proof),
        proof_of_node(&n.proofs.crash, own),
        at,
    );
    if silent && !block_down && !explained {
        out.push(alert(Class::NodeDown));
    }
    let ignored =
        (silent && !block_down && !explained && !claims.is_empty()).then_some(IgnoredBoot {
            node: n.id,
            shapes: claims,
        });
    // what the node reports about itself counts only while it reports: a silent node's last
    // conditions would only grow older. A report whose stamp lies in the future has two readings: the
    // node runs with a wrong clock, or it stopped after that report. Nobody else has heard it, so one
    // look cannot tell them apart, and the operator reads both: node-down, and what it reported
    let from_the_future = n.heard_age.is_none() && age.is_some_and(|age| age < 0);
    let reporting = from_the_future || !crate::watcher::is_silent(age, down_after);
    if reporting {
        let c = &n.conditions;
        let ahead = n.clock_off(crate::units::UnixSecs::new(now));
        let never_set = n
            .boot
            .as_ref()
            .is_some_and(|b| !b.clock_ok && lasted(Some(b.started_at), BOOT_STUCK_SECS.to_i64()));
        if lasted(c.time_sync_failed_since, TIME_SYNC_SECS.to_i64()) || never_set || ahead {
            out.push(alert(Class::TimeSync));
        }
        if lasted(c.firewall_failed_since, FIREWALL_SECS.to_i64()) {
            out.push(alert(Class::Firewall));
        }
        if lasted(c.memory_unread_since, MEMORY_UNREAD_SECS.to_i64()) {
            out.push(alert(Class::MemoryUnread));
        }
        if lasted(c.dns_fallback_since, DNS_FALLBACK_SECS.to_i64()) {
            out.push(alert(Class::DnsFallback));
        }
        if lasted(c.dns_stale_since, DNS_STALE_SECS.to_i64()) {
            out.push(alert(Class::DnsStale));
        }
        if lasted(c.control_at, CONTROL_STALE_SECS.to_i64()) {
            out.push(alert(Class::ControlStale));
        }
        if n.failed_disks > 0 {
            out.push(alert(Class::DiskFailed));
        }
        unreported_disks = n.failed_disks_unreported;
        let repair = crate::control::repair_of(n.missing_pieces, n.pg_short_groups);
        if repair.known().is_some_and(|left| left > 0)
            && lasted(n.repair_progress_at, REPAIR_STUCK_SECS.to_i64())
        {
            out.push(alert(Class::RepairStuck));
        }
        // a node that reports but whose repair counts are unknown is blind to `repair-stuck` (X-AR3-ND2):
        // the run says so
        if repair.known().is_none() {
            unknown_repair = Some(repair);
        }
    }
    if within(n.piece_lost_at, EVENT_WINDOW_SECS.to_i64()) {
        out.push(alert(Class::ChunksLost));
    }
    if within(n.pg_at_risk_at, EVENT_WINDOW_SECS.to_i64()) {
        out.push(alert(Class::PgAtRisk));
    }
    if within(n.map_refused_at, EVENT_WINDOW_SECS.to_i64()) {
        out.push(alert(Class::MapRefused));
    }
    if within(n.operator_orders_at, EVENT_WINDOW_SECS.to_i64()) {
        out.push(alert(Class::OperatorOrders));
    }
    if within(n.disk_attention_at, EVENT_WINDOW_SECS.to_i64()) {
        out.push(alert(Class::DiskAttention));
    }
    if within(n.disks_server_wide_at, EVENT_WINDOW_SECS.to_i64()) {
        out.push(alert(Class::DisksServerWide));
    }
    if within(n.disks_missing_at, EVENT_WINDOW_SECS.to_i64()) {
        out.push(alert(Class::DisksMissing));
    }
    if within(n.meta_corrupt_at, EVENT_WINDOW_SECS.to_i64()) {
        out.push(alert(Class::MetaCorrupt));
    }
    if within(n.meta_disk_full_at, EVENT_WINDOW_SECS.to_i64()) {
        out.push(alert(Class::MetaDiskFull));
    }
    if within(n.tls_pin_at, EVENT_WINDOW_SECS.to_i64()) {
        out.push(alert(Class::TlsPin));
    }
    if within(n.offsite_lag_at, EVENT_WINDOW_SECS.to_i64()) {
        out.push(alert(Class::OffsiteLag));
    }
    if within(n.offsite_missing_at, EVENT_WINDOW_SECS.to_i64()) {
        out.push(alert(Class::OffsiteMissing));
    }
    if within(n.offsite_gap_at, EVENT_WINDOW_SECS.to_i64()) {
        out.push(alert(Class::OffsiteGap));
    }
    if within(
        n.offsite_unreadable_at.map(crate::units::UnixSecs::get),
        EVENT_WINDOW_SECS.to_i64(),
    ) {
        out.push(alert(Class::OffsiteUnreadable));
    }
    if within(
        n.offsite_purge_burst_at.map(crate::units::UnixSecs::get),
        EVENT_WINDOW_SECS.to_i64(),
    ) {
        out.push(alert(Class::OffsitePurgeBurst));
    }
    if within(
        n.schema_behind_at.map(crate::units::UnixSecs::get),
        EVENT_WINDOW_SECS.to_i64(),
    ) {
        out.push(alert(Class::SchemaBehind));
    }
    if within(
        n.offsite_snapshot_stale_at.map(crate::units::UnixSecs::get),
        EVENT_WINDOW_SECS.to_i64(),
    ) {
        out.push(alert(Class::OffsiteSnapshotStale));
    }
    if within(
        n.restore_altered_at.map(crate::units::UnixSecs::get),
        EVENT_WINDOW_SECS.to_i64(),
    ) {
        out.push(alert(Class::RestoreAltered));
    }
    if n.token_until
        .is_some_and(|t| t.saturating_sub(now) < NODE_TOKEN_WARN_SECS.to_i64())
    {
        out.push(alert(Class::NodeTokenEnding));
    }
    // from Turso's rows, not the node's report: they hold for a silent node too
    if n.own_cert_until
        .is_some_and(|t| t.saturating_sub(now) < CERT_WARN_SECS.to_i64())
    {
        out.push(alert(Class::NodeCertExpiring));
    }
    if n.cert_renewal_failing {
        out.push(alert(Class::CertRenewalFailing));
    }
    if within(n.logs_dropped_at, LOGS_DROPPED_WINDOW_SECS.to_i64())
        || within(n.events_dropped_at, LOGS_DROPPED_WINDOW_SECS.to_i64())
    {
        out.push(alert(Class::LogsDropped));
    }
    (
        out,
        NodeNotes {
            ignored_boot: ignored,
            unknown_repair,
            unreported_disks,
            foreign_proofs,
            stale_proof,
        },
    )
}

/// The token server and the control plane's own tokens.
fn service_alerts(f: &Facts) -> Vec<Alert> {
    let now = f.now;
    let s = &f.service;
    let ending = |t: Option<i64>| {
        t.is_some_and(|t| t.saturating_sub(now) < SERVICE_TOKEN_WARN_SECS.to_i64())
    };
    let mut out = Vec::new();
    if s.server_errors.is_some_and(|n| n > 0) {
        out.push(Alert::plain(Class::TokenServerErrors));
    }
    if s.ct_unknown.is_some_and(|n| n > 0) {
        out.push(Alert::plain(Class::CertUnknown));
    }
    if s.token_server_tick_at
        .is_some_and(|t| now.saturating_sub(t) >= TOKEN_SERVER_STALLED_SECS.to_i64())
    {
        out.push(Alert::plain(Class::TokenServerStalled));
    }
    if ending(s.token_server_token_until) {
        out.push(Alert::plain(Class::TokenServerTokenEnding));
    }
    if ending(s.watcher_token_until) {
        out.push(Alert::plain(Class::WatcherTokenEnding));
    }
    if s.canary_failed_at
        .is_some_and(|t| now.saturating_sub(t) < EVENT_WINDOW_SECS.to_i64())
    {
        out.push(Alert::plain(Class::CanaryFailed));
    }
    // M40: the token server's address from the internet, after two failed runs in a row
    if s.token_unreachable_since
        .is_some_and(|t| now.saturating_sub(t) >= PROBE_FAIL_SECS.to_i64())
    {
        out.push(Alert::plain(Class::TokenServerUnreachable));
    }
    // ENTERPRISE27 n19: the daily report's notice, once a day from 07:00 UTC while there are
    // servers to report on
    let due_at = now - now.rem_euclid(86_400) + DAILY_REPORT_SECS_OF_DAY;
    if !f.nodes.is_empty() && now >= due_at && s.daily_report_at.is_none_or(|t| t < due_at) {
        out.push(Alert::plain(Class::DailyReport));
    }
    // ENTERPRISE27 M41: a canary that never ran is no canary either, once the first server has
    // been registered for a day
    let at = crate::units::UnixSecs::<crate::units::WorkerClock>::new(now);
    let first_server = f.nodes.iter().map(|n| n.registered_ago(at)).max();
    let never = s.canary_at.is_none() && first_server.is_some_and(|ago| ago >= CANARY_FIRST_SECS);
    if never
        || s.canary_at
            .is_some_and(|t| now.saturating_sub(t) >= CANARY_STALLED_SECS.to_i64())
    {
        out.push(Alert::plain(Class::CanaryStalled));
    }
    if s.turso_export_at
        .is_some_and(|t| now.saturating_sub(t) >= BACKUP_STALE_SECS.to_i64())
    {
        out.push(Alert::plain(Class::BackupStale));
    }
    if s.operator_credential_at
        .is_some_and(|t| now.saturating_sub(t) < OPERATOR_CREDENTIAL_WINDOW_SECS.to_i64())
    {
        out.push(Alert::plain(Class::OperatorCredential));
    }
    if s.restore_unreported_at
        .is_some_and(|t| now.saturating_sub(t.get()) < RESTORE_UNREPORTED_WINDOW_SECS.to_i64())
    {
        out.push(Alert::plain(Class::RestoreUnreported));
    }
    let fresh = s
        .capacity
        .filter(|c| now.saturating_sub(c.at) < CAPACITY_STATUS_STALE_SECS.to_i64());
    if let Some(c) = fresh {
        if c.growth {
            out.push(Alert::plain(Class::CapacityGrowth));
        }
        if c.fill {
            out.push(Alert::plain(Class::TierFill));
        }
        if c.closed > 0 {
            out.push(Alert::plain(Class::TierClosed));
        }
    }
    if s.open_reversals.is_some_and(|n| n > 0) {
        out.push(Alert::plain(Class::PaymentReversal));
    }
    // X-AR3-M1: money taken for a checkout that cannot be served pages until a refund answers it
    if s.late_payments.is_some_and(|n| n > 0) {
        out.push(Alert::plain(Class::LatePayment));
    }
    out
}

/// What a `pages` row says about its class (REVIEW28 X-AR3-ND1). A page whose class this build does
/// not know is not a page from before the alerts: reading it as `None` closed live pages of a newer
/// watcher's classes without a word whenever the Worker was rolled back (it is deployed apart from azctl).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PageClass {
    /// A class this build knows: its rule judges the page.
    Known(Class),
    /// A page from before the alerts, whose `class` is null: there is no class to notify with, so it
    /// closes quietly.
    #[default]
    Legacy,
    /// A class this build does not know (a newer watcher or azctl wrote the page): nothing says its
    /// condition is gone, so it stays open and every run says so ([`crate::watcher::page_problems`]). The page
    /// row carries its own words and severity, and the run tells it by them ([`Foreign`], X-DELTA-NODE6-8);
    /// `azctl alerts resolve` closes it.
    Unknown(String),
    /// A class a release removed or renamed ([`RETIRED`]): its condition is no rule of this build any more, so
    /// the page closes quietly, as one from before the alerts does.
    Retired(String),
}

/// The ids of the classes a release removed or renamed: an open page of one resolves quietly instead of staying
/// open for ever as a page of an unknown class (X-DELTA-NODE6-8). A release that takes a class out of
/// [`Class::ALL`] puts its id here, and a test fails when an id of the previous release's classes is in
/// neither list (`tests/class_ids_released.txt`, appended to when a release goes out).
pub const RETIRED: &[&str] = &[];

impl PageClass {
    /// The class of a `class` column: null (or no such column) is [`PageClass::Legacy`], an id this
    /// build knows is [`PageClass::Known`], one a release retired ([`RETIRED`]) is [`PageClass::Retired`],
    /// any other text is [`PageClass::Unknown`].
    pub fn of_column(column: Option<&str>) -> PageClass {
        PageClass::of_column_with(column, RETIRED)
    }

    /// [`PageClass::of_column`] with the retired ids given (a test's own list; production passes [`RETIRED`]).
    pub fn of_column_with(column: Option<&str>, retired: &[&str]) -> PageClass {
        match column {
            None => PageClass::Legacy,
            Some(id) => match Class::from_id(id) {
                Some(class) => PageClass::Known(class),
                None if retired.contains(&id) => PageClass::Retired(id.to_string()),
                None => PageClass::Unknown(id.to_string()),
            },
        }
    }

    /// The class when this build knows it.
    pub fn known(&self) -> Option<Class> {
        match self {
            PageClass::Known(class) => Some(*class),
            PageClass::Legacy | PageClass::Unknown(_) | PageClass::Retired(_) => None,
        }
    }

    /// Whether an operator may close a page of this class by hand (`azctl alerts resolve`): only what no rule
    /// of this build judges, a class it does not know and one a release retired. A page of a class it knows is
    /// the watcher's: its rule says when the condition is gone.
    pub fn resolvable_by_hand(&self) -> bool {
        matches!(self, PageClass::Unknown(_) | PageClass::Retired(_))
    }
}

/// A `pages` row as [`reconcile`] and [`due_notices`] see it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageRow {
    /// The row's id, for the updates [`reconcile`] returns and for [`Notice::page`].
    pub id: i64,
    /// The page's key (`kind`); a page from before the alerts holds its old key here.
    pub key: String,
    /// The page's class: a page from before the alerts closes without a notice, one of a class this
    /// build does not know stays open ([`PageClass`]).
    pub class: PageClass,
    /// The node the page is about (node classes).
    pub node: Option<i64>,
    /// The block the page is about, or its node's block.
    pub block: Option<i64>,
    /// When the page opened: due notices go the oldest first, and a test page whose notice never
    /// went out expires a day after it.
    pub opened_at: i64,
    /// When its notice went out; none while it waits (a failed delivery, a mute, the rate limit).
    pub delivered_at: Option<i64>,
    /// When the page resolved; none while it is open.
    pub resolved_at: Option<i64>,
    /// When its all-clear went out.
    pub resolved_sent_at: Option<i64>,
    /// Since when its condition is gone; it resolves once that lasts the class's clear time.
    pub clear_since: Option<i64>,
    /// What the notice of its class counts, from THIS run's facts ([`tally_of`]); never stored. None for a
    /// class that does not count.
    pub tally: Option<Tally>,
    /// The words the page row stores (`pages.message`): the text its opener wrote. A page of a class this
    /// build does not know is told by them ([`Foreign`], X-DELTA-NODE6-8); none when the column is missing.
    pub message: Option<String>,
    /// The severity the page row stores (`pages.severity`), as the opener wrote it; none when the column is
    /// missing or its text is no severity this build knows.
    pub severity: Option<Severity>,
}

/// A change [`reconcile`] makes to the page rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A new page for an alert without an open one.
    Open(Alert),
    /// The condition of page `id` went away (`Some`: since when) or came back (`None`).
    Clearing {
        id: i64,
        since: Option<i64>,
    },
    Resolve {
        id: i64,
    },
}

/// The changes that bring the open pages in line with `wanted` at `now`. `rows` holds the open
/// pages (and may hold resolved ones, which are left alone).
pub fn reconcile(rows: &[PageRow], wanted: &[Alert], now: i64) -> Vec<Step> {
    let open: Vec<&PageRow> = rows.iter().filter(|r| r.resolved_at.is_none()).collect();
    let wanted_keys: Vec<String> = wanted.iter().map(Alert::key).collect();
    let mut steps = Vec::new();
    for (w, key) in wanted.iter().zip(&wanted_keys) {
        match open
            .iter()
            .find(|r| r.class.known().is_some() && r.key == *key)
        {
            Some(r) if r.clear_since.is_some() => steps.push(Step::Clearing {
                id: r.id,
                since: None,
            }),
            Some(_) => {}
            None => {
                let step = Step::Open(*w);
                if !steps.contains(&step) {
                    steps.push(step);
                }
            }
        }
    }
    for r in &open {
        let class = match &r.class {
            PageClass::Known(class) => *class,
            // a page from before the alerts has no class to notify with, and one of a class a release retired
            // has no rule that could keep it: each closes quietly
            PageClass::Legacy | PageClass::Retired(_) => {
                steps.push(Step::Resolve { id: r.id });
                continue;
            }
            // X-AR3-ND1: a class this build does not know was opened by a newer watcher or azctl: no
            // rule here can say its condition is gone, so it stays exactly as it is
            PageClass::Unknown(_) => continue,
        };
        if wanted_keys.contains(&r.key) {
            continue;
        }
        // nothing evaluates a test page: it closes once it went out, or after a day
        if class == Class::Test {
            if r.delivered_at.is_some()
                || now.saturating_sub(r.opened_at) > TEST_EXPIRES_SECS.to_i64()
            {
                steps.push(Step::Resolve { id: r.id });
            }
            continue;
        }
        let clear_secs = class.rule().clear_secs;
        match r.clear_since {
            _ if clear_secs == Secs::ZERO => steps.push(Step::Resolve { id: r.id }),
            None => steps.push(Step::Clearing {
                id: r.id,
                since: Some(now),
            }),
            Some(t) if now.saturating_sub(t) >= clear_secs.to_i64() => {
                steps.push(Step::Resolve { id: r.id })
            }
            Some(_) => {}
        }
    }
    steps
}

/// `steps` without the ones that would clear or resolve a page of a class this run could not look at
/// ([`Facts::blind`]): nothing says its condition is gone, so the page stays exactly as it is - never
/// resolved on a value nobody read (X-AR3-M1). Opening is untouched: a class that was not read is not wanted.
pub fn keep_unread(steps: Vec<Step>, rows: &[PageRow], blind: &[Class]) -> Vec<Step> {
    let blind_page = |id: i64| {
        rows.iter()
            .find(|r| r.id == id)
            .and_then(|r| r.class.known())
            .is_some_and(|class| blind.contains(&class))
    };
    steps
        .into_iter()
        .filter(|step| match step {
            Step::Open(_) => true,
            Step::Clearing { id, .. } | Step::Resolve { id } => !blind_page(*id),
        })
        .collect()
}

/// A mute: pages of `class` (about `node` / `block` when given) open but send nothing until
/// `until`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mute {
    /// The class it silences.
    pub class: Class,
    /// Only this node's pages; none for every node.
    pub node: Option<i64>,
    /// Only this block's pages; none for every block.
    pub block: Option<i64>,
    /// When the mute ends; a page still open then sends its notice.
    pub until: i64,
}

impl Mute {
    /// Whether this mute silences a page of `class` about `node` / `block` at `now`.
    pub fn covers(&self, class: Class, node: Option<i64>, block: Option<i64>, now: i64) -> bool {
        self.class == class
            && now < self.until
            && self.node.is_none_or(|n| node == Some(n))
            && self.block.is_none_or(|b| block == Some(b))
    }
}

/// The longest silence: 90 days. A silence always ends; a condition that should never page again
/// is a change to the rules, not a silence.
pub const MAX_SILENCE_SECS: Secs = Secs::hours(90 * 24);

/// The labels a silence can match on: the alert's class, the node and block it is about, the site
/// its node stands at, and its severity.
pub const SILENCE_LABELS: [&str; 5] = ["alert", "node", "block", "site", "severity"];

/// One `label=value` of a silence; every matcher of a silence must hold (equality).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Matcher {
    /// One of [`SILENCE_LABELS`].
    pub label: String,
    /// The value, normalised: a node or block as its bare id (`n3` and `3` are the same node).
    pub value: String,
}

impl Matcher {
    /// `alert=offsite-missing`, `node=7` (or `n7`), `block=2`, `site=ams1`, `severity=critical`.
    /// An unknown label, alert class or severity is an error, so a typo cannot silence nothing
    /// while looking like it silences something.
    pub fn parse(text: &str) -> Result<Matcher, String> {
        let (label, value) = text
            .split_once('=')
            .map(|(l, v)| (l.trim(), v.trim()))
            .ok_or_else(|| format!("`{text}`: a matcher is label=value"))?;
        let value = match label {
            "alert" => Class::from_id(value)
                .map(|c| c.id().to_string())
                .ok_or_else(|| format!("no alert class `{value}`"))?,
            "node" | "block" => {
                let bare = value.trim_start_matches(if label == "node" { 'n' } else { 'b' });
                bare.parse::<i64>()
                    .map(|n| n.to_string())
                    .map_err(|_| format!("`{value}`: a {label} is named by its id"))?
            }
            "site" if !value.is_empty() => value.to_string(),
            "severity" => Severity::from_text(value)
                .map(|s| s.as_str().to_string())
                .ok_or_else(|| format!("no severity `{value}` (critical, warning, notice)"))?,
            _ => {
                return Err(format!(
                    "`{text}`: the labels are {}",
                    SILENCE_LABELS.join(", ")
                ))
            }
        };
        Ok(Matcher {
            label: label.to_string(),
            value,
        })
    }

    /// `label=value`, as `parse` reads it.
    pub fn text(&self) -> String {
        format!("{}={}", self.label, self.value)
    }
}

/// What the notice of a class that counts says besides its ids (X-DELTA-NODE6-9): how many wait, and how long the
/// oldest has waited. The watcher builds it from the run's facts ([`tally_of`]) and the page rows carry it to the
/// notice ([`PageRow::tally`]); it is no stored fact, so a notice that waited for a channel says the count of the run
/// that sends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tally {
    /// How many wait.
    pub count: u32,
    /// How long the oldest has waited; none when its age is not known.
    pub oldest: Option<Secs>,
}

impl Tally {
    /// `3 late payments, the oldest 2 days`: the count of `noun` and the age of the oldest, in whole days.
    fn words(&self, noun: &str) -> String {
        let plural = if self.count == 1 { "" } else { "s" };
        let age = match self.oldest.map(|a| a.get() / 86_400) {
            None => String::new(),
            Some(0) => ", the oldest under a day".to_string(),
            Some(1) => ", the oldest 1 day".to_string(),
            Some(days) => format!(", the oldest {days} days"),
        };
        format!("{} {noun}{plural}{age}", self.count)
    }
}

/// The tally the notice of `class` carries in a run of `f`: the late payments that wait for the operator, how many
/// and since when; none for a class that does not count, or when none waits or the count was not read.
pub fn tally_of(class: Class, f: &Facts) -> Option<Tally> {
    match class {
        Class::LatePayment => {
            let count = f.service.late_payments.filter(|n| *n > 0)?;
            let now = crate::units::UnixSecs::<crate::units::WorkerClock>::new(f.now);
            Some(Tally {
                count: u32::try_from(count).unwrap_or(u32::MAX),
                oldest: f.service.late_oldest.and_then(|at| now.since(at)),
            })
        }
        _ => None,
    }
}

/// The notice of the opening of a page of `class` about `node` / `block`, with its `tally` when the class counts:
/// `Azlin warning: 3 late payments, the oldest 2 days: refund or serve them. Open AzCtl.` Any other class, and a
/// class without a tally, reads as [`render`] has it.
pub fn render_tallied(
    class: Class,
    node: Option<i64>,
    block: Option<i64>,
    tally: Option<Tally>,
) -> String {
    match (class, tally) {
        (Class::LatePayment, Some(t)) => format!(
            "Azlin {}: {}: refund or serve {}. Open AzCtl.",
            class.rule().severity.as_str(),
            t.words("late payment"),
            if t.count == 1 { "it" } else { "them" }
        ),
        _ => render(class, node, block, false),
    }
}

/// The labels of one page, which silences match on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Labels {
    /// The class's id (`offsite-missing`).
    pub alert: String,
    /// The node it is about.
    pub node: Option<i64>,
    /// The block it is about, or its node's block.
    pub block: Option<i64>,
    /// The site its node stands at (`nodes.site`), when it has one.
    pub site: Option<String>,
    /// The class's severity.
    pub severity: Severity,
}

impl Labels {
    /// The labels of a page of `class` about `node` / `block`; `sites` maps node ids to sites.
    pub fn of(
        class: Class,
        node: Option<i64>,
        block: Option<i64>,
        sites: &std::collections::BTreeMap<i64, String>,
    ) -> Labels {
        Labels {
            alert: class.id().to_string(),
            node,
            block,
            site: node.and_then(|n| sites.get(&n).cloned()),
            severity: class.rule().severity,
        }
    }

    fn get(&self, label: &str) -> Option<String> {
        match label {
            "alert" => Some(self.alert.clone()),
            "node" => self.node.map(|n| n.to_string()),
            "block" => self.block.map(|b| b.to_string()),
            "site" => self.site.clone(),
            "severity" => Some(self.severity.as_str().to_string()),
            _ => None,
        }
    }
}

/// A silence: pages whose labels match every matcher open and are listed as silenced, but notify
/// nobody until `ends_at`. Kept in `alert_silences`; `azctl alert silence` makes, lists and ends
/// them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Silence {
    /// The row's id (`silence expire <id>`); 0 before it is stored, and for a mute.
    pub id: i64,
    /// What it matches; never empty.
    pub matchers: Vec<Matcher>,
    /// When it began.
    pub starts_at: i64,
    /// When it ends by itself; `silence expire` moves it to now.
    pub ends_at: i64,
    /// Why, in the operator's words.
    pub reason: String,
    /// Who made it.
    pub author: String,
}

impl Silence {
    /// A silence from `starts_at` for `secs`. Refused: no matcher (it would silence everything),
    /// no reason or author, and a duration that is not positive or longer than
    /// [`MAX_SILENCE_SECS`].
    pub fn new(
        id: i64,
        matchers: Vec<Matcher>,
        starts_at: i64,
        secs: Secs,
        reason: &str,
        author: &str,
    ) -> Result<Silence, String> {
        if matchers.is_empty() {
            return Err("a silence needs at least one --match".into());
        }
        if reason.trim().is_empty() {
            return Err("a silence needs a --reason".into());
        }
        if author.trim().is_empty() {
            return Err("a silence needs an author".into());
        }
        if secs == Secs::ZERO {
            return Err("a silence needs a duration (--for 14d)".into());
        }
        if secs > MAX_SILENCE_SECS {
            return Err(format!(
                "a silence lasts at most {} days",
                MAX_SILENCE_SECS.get() / 86_400
            ));
        }
        Ok(Silence {
            id,
            matchers,
            starts_at,
            ends_at: starts_at.saturating_add(secs.to_i64()),
            reason: reason.trim().to_string(),
            author: author.trim().to_string(),
        })
    }

    /// Whether it holds back a page with `labels` at `now`.
    pub fn covers(&self, labels: &Labels, now: i64) -> bool {
        self.starts_at <= now
            && now < self.ends_at
            && !self.matchers.is_empty()
            && self
                .matchers
                .iter()
                .all(|m| labels.get(&m.label).as_deref() == Some(m.value.as_str()))
    }
}

/// A mute is a silence on its class, and its node or block when it names one.
impl From<&Mute> for Silence {
    fn from(m: &Mute) -> Silence {
        let mut matchers = vec![Matcher {
            label: "alert".into(),
            value: m.class.id().to_string(),
        }];
        if let Some(n) = m.node {
            matchers.push(Matcher {
                label: "node".into(),
                value: n.to_string(),
            });
        }
        if let Some(b) = m.block {
            matchers.push(Matcher {
                label: "block".into(),
                value: b.to_string(),
            });
        }
        Silence {
            id: 0,
            matchers,
            starts_at: i64::MIN,
            ends_at: m.until,
            reason: "mute".into(),
            author: String::new(),
        }
    }
}

/// The first silence of `silences` that holds back a page of `class` about `node` / `block` at
/// `now`; its id (0 for a mute).
pub fn silenced_by(
    silences: &[Silence],
    class: Class,
    node: Option<i64>,
    block: Option<i64>,
    sites: &std::collections::BTreeMap<i64, String>,
    now: i64,
) -> Option<i64> {
    let labels = Labels::of(class, node, block, sites);
    silences
        .iter()
        .find(|s| s.covers(&labels, now))
        .map(|s| s.id)
}

/// One message to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The page it is about; none for the rate limit's summary.
    pub page: Option<i64>,
    /// The page's key (`node-down:n7`), for the plain webhook's body.
    pub key: String,
    /// The class: its severity orders the notices; the plain webhook and the e-mail's "what to do"
    /// read it.
    pub class: Class,
    /// The node it is about, for the plain webhook's body and the e-mail's "what to do".
    pub node: Option<i64>,
    /// The block it is about, for the plain webhook's body and the e-mail's "what to do".
    pub block: Option<i64>,
    /// The all-clear of a resolved page.
    pub resolved: bool,
    /// The message, from [`render`].
    pub text: String,
    /// Set for the notice of a page of a class this build does not know: `class` is then only a placeholder
    /// and the words and the weight are the page's own ([`Foreign`], X-DELTA-NODE6-8).
    pub foreign: Option<Foreign>,
}

/// What a page of a class this build does not know says about itself (X-DELTA-NODE6-8): a newer watcher opened it and
/// its channel was down, or the Worker was rolled back before the notice went out. The page row stores the words
/// (`message`) and the severity, so the notice is told by them: the operator learns what the newer build saw, instead
/// of nothing at all. The words are cut and cleaned ([`foreign_text`]), the class is the id the row names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foreign {
    /// The class id the row names (a plain id, or "unreadable").
    pub class: String,
    /// The severity the row stores; a warning when it stores none this build reads.
    pub severity: Severity,
}

/// The most characters of a stored text a notice carries.
pub const FOREIGN_TEXT_MAX: usize = 300;

/// How long a repeat of a page of an unknown class waits behind the last one told (its own rule is not here).
pub const FOREIGN_DEDUP_SECS: Secs = Secs::hours(6);

/// The text of a notice for a page of the class `class`, which this build does not know, from the `message` the row
/// stores: its printable ASCII only (another byte reads as `?`), at most [`FOREIGN_TEXT_MAX`] characters, and the
/// class named, so the operator knows why this reads unlike every other notice. None when the row stores no words.
pub fn foreign_text(class: &str, message: Option<&str>) -> Option<String> {
    let clean = foreign_words(message)?;
    Some(format!(
        "{clean} (class {}, which this watcher does not know)",
        foreign_class(class)
    ))
}

/// The words a page row stores, cleaned for a notice or a list: trimmed, printable ASCII only (another byte reads as `?`),
/// at most [`FOREIGN_TEXT_MAX`] characters; none when the row stores none or only blanks.
pub fn foreign_words(message: Option<&str>) -> Option<String> {
    let message = message.map(str::trim).filter(|m| !m.is_empty())?;
    Some(
        message
            .chars()
            .map(|c| {
                if c.is_ascii() && !c.is_ascii_control() {
                    c
                } else {
                    '?'
                }
            })
            .take(FOREIGN_TEXT_MAX)
            .collect(),
    )
}

/// The class id of a page row as a notice names it: a plain id as it is, anything else as `unreadable`.
pub fn foreign_class(class: &str) -> String {
    plain_id(class, 64).unwrap_or_else(|| "unreadable".to_string())
}

/// `id` when it is a plain id (lower-case letters, digits and `-`, `_`, `:`, `.`; at most `max` characters), else none:
/// what a row of the control database may put into a notice besides its words.
fn plain_id(id: &str, max: usize) -> Option<String> {
    let plain = !id.is_empty()
        && id.len() <= max
        && id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b':' | b'.')
        });
    plain.then(|| id.to_string())
}

impl Notice {
    /// The notice of `alert` opening, for page `page`.
    pub fn opening(page: Option<i64>, alert: &Alert) -> Notice {
        Notice {
            page,
            key: alert.key(),
            class: alert.class,
            node: alert.node,
            block: alert.block,
            resolved: false,
            text: alert.text(),
            foreign: None,
        }
    }

    /// How urgent the notice is: its class's, or the page's own for a class this build does not know.
    pub fn severity(&self) -> Severity {
        match &self.foreign {
            Some(f) => f.severity,
            None => self.class.rule().severity,
        }
    }

    /// The class id the notice names: the class's, or the id the page row names for one this build does not know.
    pub fn class_id(&self) -> String {
        match &self.foreign {
            Some(f) => f.class.clone(),
            None => self.class.id().to_string(),
        }
    }
}

/// What a run sends: the notices within the rate limit, and how many wait for a later run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Due {
    /// What to send this run, the most severe first.
    pub notices: Vec<Notice>,
    /// How many notices the rate limit holds back; they go out on a later run.
    pub held: usize,
}

/// [`due_notices_with`] after `mutes` only (each a silence on its class, node and block).
pub fn due_notices(rows: &[PageRow], mutes: &[Mute], now: i64, last_more_at: Option<i64>) -> Due {
    let silences: Vec<Silence> = mutes.iter().map(Silence::from).collect();
    due_notices_with(
        rows,
        &silences,
        &std::collections::BTreeMap::new(),
        now,
        last_more_at,
    )
}

/// The notices due at `now` for `rows` (the open pages and the ones resolved within the last week,
/// for the dedup windows and the hourly count), after `silences` (matched on each page's labels;
/// `sites` gives a node's site), the dedup windows and the rate limit. `last_more_at` is when the
/// last [`Class::More`] notice went out. A silenced page stays open and undelivered, so it pages
/// on the first run after its silence ends.
pub fn due_notices_with(
    rows: &[PageRow],
    silences: &[Silence],
    sites: &std::collections::BTreeMap<i64, String>,
    now: i64,
    last_more_at: Option<i64>,
) -> Due {
    let notice = |r: &PageRow, class: Class, resolved: bool| Notice {
        page: Some(r.id),
        key: r.key.clone(),
        class,
        node: r.node,
        block: r.block,
        resolved,
        // the opening of a class that counts says how many wait (X-DELTA-NODE6-9)
        text: if resolved {
            render(class, r.node, r.block, true)
        } else {
            render_tallied(class, r.node, r.block, r.tally)
        },
        foreign: None,
    };
    // The notice a page of the class `id`, which this build does not know, is due, with its place in the order: only an open
    // page that was never told and whose row stores words, not held back by a silence (one cannot name the class, but one on
    // the node, the block, the site or the severity holds), and not within `FOREIGN_DEDUP_SECS` of the last notice of the
    // same key on another row. Its severity is the row's own (X-DELTA-NODE6-8).
    let foreign_due = |r: &PageRow, id: &str| -> Option<((Severity, bool, i64, i64), Notice)> {
        if r.resolved_at.is_some() || r.delivered_at.is_some() {
            return None;
        }
        let text = foreign_text(id, r.message.as_deref())?;
        let severity = r.severity.unwrap_or(Severity::Warning);
        let labels = Labels {
            alert: foreign_class(id),
            node: r.node,
            block: r.block,
            site: r.node.and_then(|n| sites.get(&n).cloned()),
            severity,
        };
        if silences.iter().any(|s| s.covers(&labels, now)) {
            return None;
        }
        let last = rows
            .iter()
            .filter(|o| o.key == r.key && o.id != r.id)
            .filter_map(|o| o.delivered_at)
            .max();
        if last.is_some_and(|t| now.saturating_sub(t) < FOREIGN_DEDUP_SECS.to_i64()) {
            return None;
        }
        Some((
            (severity, false, r.opened_at, r.id),
            Notice {
                page: Some(r.id),
                key: r.key.clone(),
                // a placeholder: the notice names the page's own class and weight (`Notice::foreign`)
                class: Class::More,
                node: r.node,
                block: r.block,
                resolved: false,
                text,
                foreign: Some(Foreign {
                    class: foreign_class(id),
                    severity,
                }),
            },
        ))
    };
    let mut due: Vec<((Severity, bool, i64, i64), Notice)> = Vec::new();
    for r in rows {
        // a page of a class this build does not know is told by its own stored words, at its stored severity
        // (X-DELTA-NODE6-8); it has no all-clear (the words of one are not stored)
        if let PageClass::Unknown(id) = &r.class {
            if let Some(entry) = foreign_due(r, id) {
                due.push(entry);
            }
            continue;
        }
        let Some(class) = r.class.known() else {
            continue;
        };
        let rule = class.rule();
        match r.resolved_at {
            None if r.delivered_at.is_none() => {
                if silenced_by(silences, class, r.node, r.block, sites, now).is_some() {
                    continue;
                }
                // the same key's last notice, on any of its rows: a flapping condition waits
                let last = rows
                    .iter()
                    .filter(|o| o.key == r.key && o.id != r.id)
                    .filter_map(|o| o.delivered_at)
                    .max();
                if last.is_some_and(|t| now.saturating_sub(t) < rule.dedup_secs.to_i64()) {
                    continue;
                }
                due.push((
                    (rule.severity, false, r.opened_at, r.id),
                    notice(r, class, false),
                ));
            }
            // an all-clear only for a page whose opening went out, and not days late; a mute
            // does not hold it back (it says a known problem ended)
            Some(resolved)
                if r.delivered_at.is_some()
                    && r.resolved_sent_at.is_none()
                    && !rule.cleared.is_empty()
                    && now.saturating_sub(resolved) < RESOLVED_NOTICE_SECS.to_i64() =>
            {
                due.push((
                    (rule.severity, true, resolved, r.id),
                    notice(r, class, true),
                ));
            }
            _ => {}
        }
    }
    // the most severe first, an opening before an all-clear, the oldest first
    due.sort_by_key(|a| a.0);
    let hour_ago = now.saturating_sub(3600);
    let sent_last_hour: usize = rows
        .iter()
        .map(|r| {
            usize::from(r.delivered_at.is_some_and(|t| t > hour_ago))
                + usize::from(r.resolved_sent_at.is_some_and(|t| t > hour_ago))
        })
        .sum();
    // a critical page goes out whatever the hour's cap says (at most a run's worth): data or
    // service at risk never waits up to an hour behind other notices (TESTREVIEW27
    // alerts_tests.rs:997); the most severe come first, so they are the ones taken
    let critical = due
        .iter()
        .filter(|(k, _)| k.0 == Severity::Critical && !k.1)
        .count()
        .min(MAX_NOTICES_PER_RUN);
    let room = MAX_NOTICES_PER_RUN
        .min(MAX_NOTICES_PER_HOUR.saturating_sub(sent_last_hour))
        .max(critical);
    let held = due.len().saturating_sub(room);
    let mut notices: Vec<Notice> = due.into_iter().take(room).map(|(_, n)| n).collect();
    let more_due = last_more_at
        .is_none_or(|t| now.saturating_sub(t) >= Class::More.rule().dedup_secs.to_i64());
    if held > 0 && more_due {
        notices.push(Notice::opening(None, &Alert::plain(Class::More)));
    }
    Due { notices, held }
}

/// When the second channels (a plain webhook, e-mail) get a notice: `ALERT_SECOND`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondMode {
    /// Every notice, next to Discord.
    Always,
    /// Only a notice Discord did not take (or every one when no Discord webhook is set).
    Fallback,
}

impl SecondMode {
    /// `always`, else the default `fallback`.
    pub fn parse(v: Option<&str>) -> SecondMode {
        match v.map(str::trim) {
            Some("always") => SecondMode::Always,
            _ => SecondMode::Fallback,
        }
    }

    /// Whether the second channels get a notice that Discord took (`Some(true)`), refused
    /// (`Some(false)`) or had no webhook for (`None`).
    pub fn wants(self, discord: Option<bool>) -> bool {
        self == SecondMode::Always || discord != Some(true)
    }
}

/// The Discord webhook body of `n`: its text, mentioning nobody.
pub fn discord_body(n: &Notice) -> Value {
    json!({"content": n.text, "username": "Azlin", "allowed_mentions": {"parse": []}})
}

/// The plain webhook body of `n` (ntfy, a Matrix hook, a mail relay): the text and the same
/// fields as ids and table words.
pub fn webhook_body(n: &Notice) -> Value {
    json!({
        "text": n.text,
        "class": n.class_id(),
        "severity": n.severity().as_str(),
        "state": if n.resolved { "resolved" } else { "open" },
        "node": n.node,
        "block": n.block,
        "key": n.key,
    })
}

/// What to do about the page of `n`: the class's text from the table, or for a page of a class this build does not
/// know the one thing this build can say: where to look and how to close it.
fn what_to_do(n: &Notice) -> String {
    match &n.foreign {
        None => todo(n.class, n.node, n.block),
        Some(_) => format!(
            "a newer watcher or azctl than this one wrote this page, so this build can say no more than its notice; `azctl alerts list` shows it, and `azctl alerts resolve {}` closes it once its cause is gone",
            plain_id(&n.key, 96).unwrap_or_else(|| "<key>".to_string())
        ),
    }
}

/// The e-mail of `n`: the subject is the notice, the body adds what to do from the table.
pub fn mail(n: &Notice) -> (String, String) {
    let body = if n.resolved {
        format!("{}\n", n.text)
    } else {
        format!("{}\n\nWhat to do: {}\n", n.text, what_to_do(n))
    };
    (n.text.clone(), body)
}

#[cfg(test)]
#[path = "tests/alerts_tests.rs"]
mod tests;
