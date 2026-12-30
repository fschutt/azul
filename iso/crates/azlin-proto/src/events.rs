//! The kinds of `node_events` (§7.8), one enum for every place that names one (ARCH27 RF1, K9):
//! the node that emits them (a log target `azlin::<kind>`, `event!`, `status_event`), the
//! watcher's queries and rules that read them, and the harness that waits for them. A kind the
//! node writes is one of these (azinit's `every_event_kind_the_node_writes_is_an_event_kind`
//! scans its sources), and each says how the watcher reads it: paged by its rules, or recorded
//! for the operator only. Before, the harness waited for kinds nothing emitted (`pg_degraded`,
//! `disk_refused`, `chunk_lost`, K9-8, K9-10) and readers counted kinds of the old store only
//! (`repair_started`, K9-9).

use serde::{Deserialize, Serialize};

/// How the watcher reads a kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventClass {
    /// Its newest time per node opens a page ([`crate::watcher::events_sql`]).
    Paged,
    /// Paged at error level only (`disk_full`: the metadata disk's; a data disk's is a warning).
    PagedAtError,
    /// A query of its own reads it (`backup_export`'s newest success, an operator's grant).
    OwnQuery,
    /// Recorded for the operator (`azctl events`, the daily report); no rule reads it.
    Info,
}

/// Who writes a kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    /// A node (`node_id` >= 1): s3d or init.
    Node,
    /// The control plane (`node_id` 0): the token server or azctl.
    ControlPlane,
}

macro_rules! event_kinds {
    ($($variant:ident = $wire:literal => $class:expr, $origin:expr;)*) => {
        /// A kind of `node_events`; its wire name is the column's value.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum EventKind {
            $($variant,)*
        }

        impl EventKind {
            /// Every kind.
            pub const ALL: &'static [EventKind] = &[$(EventKind::$variant,)*];

            /// The wire name (`disk_failed`).
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(EventKind::$variant => $wire,)*
                }
            }

            /// How the watcher reads it.
            pub const fn class(self) -> EventClass {
                match self {
                    $(EventKind::$variant => $class,)*
                }
            }

            /// Who writes it.
            pub const fn origin(self) -> Origin {
                match self {
                    $(EventKind::$variant => $origin,)*
                }
            }
        }
    };
}

event_kinds! {
    Admin = "admin" => EventClass::Info, Origin::Node;
    AdminLogin = "admin_login" => EventClass::Info, Origin::Node;
    AdminToken = "admin_token" => EventClass::Info, Origin::Node;
    Audit = "audit" => EventClass::Info, Origin::Node;
    BackupExport = "backup_export" => EventClass::OwnQuery, Origin::Node;
    // the S3 front cut request bodies or GET streams that went over their budget (idle, too slow);
    // told once a minute with the counts, naming no client
    BodyCut = "body_cut" => EventClass::Info, Origin::Node;
    Bootstrap = "bootstrap" => EventClass::Info, Origin::Node;
    BucketArchive = "bucket_archive" => EventClass::Info, Origin::Node;
    BucketMove = "bucket_move" => EventClass::Info, Origin::Node;
    Burnin = "burnin" => EventClass::Info, Origin::Node;
    Cache = "cache" => EventClass::Info, Origin::Node;
    Canary = "canary" => EventClass::Info, Origin::Node;
    ChunkMismatch = "chunk_mismatch" => EventClass::Info, Origin::Node;
    Cluster = "cluster" => EventClass::Info, Origin::Node;
    ClusterIdentity = "cluster_identity" => EventClass::Info, Origin::Node;
    CodewordAudit = "codeword_audit" => EventClass::Info, Origin::Node;
    ColdExport = "cold_export" => EventClass::Info, Origin::Node;
    ColdMover = "cold_mover" => EventClass::Info, Origin::Node;
    Compaction = "compaction" => EventClass::Info, Origin::Node;
    ConnLimit = "conn_limit" => EventClass::Info, Origin::Node;
    Control = "control" => EventClass::Info, Origin::Node;
    ControlCache = "control_cache" => EventClass::Info, Origin::Node;
    ControlPoll = "control_poll" => EventClass::Info, Origin::Node;
    ControlToken = "control_token" => EventClass::Info, Origin::Node;
    DataDir = "data_dir" => EventClass::Info, Origin::Node;
    Disk = "disk" => EventClass::Info, Origin::Node;
    DiskAdded = "disk_added" => EventClass::Info, Origin::Node;
    DiskAttention = "disk_attention" => EventClass::Paged, Origin::Node;
    DiskEvacuateFailed = "disk_evacuate_failed" => EventClass::Info, Origin::Node;
    DiskEvacuated = "disk_evacuated" => EventClass::Info, Origin::Node;
    DiskEvacuating = "disk_evacuating" => EventClass::Info, Origin::Node;
    DiskFailed = "disk_failed" => EventClass::Info, Origin::Node;
    DiskFull = "disk_full" => EventClass::PagedAtError, Origin::Node;
    DiskHealth = "disk_health" => EventClass::Info, Origin::Node;
    DiskMove = "disk_move" => EventClass::Info, Origin::Node;
    DiskRequest = "disk_request" => EventClass::Info, Origin::Node;
    DiskReturned = "disk_returned" => EventClass::Info, Origin::Node;
    DisksMissing = "disks_missing" => EventClass::Paged, Origin::Node;
    DisksServerWide = "disks_server_wide" => EventClass::Paged, Origin::Node;
    Dns = "dns" => EventClass::Info, Origin::Node;
    DnsForget = "dns_forget" => EventClass::Info, Origin::Node;
    Durable = "durable" => EventClass::Info, Origin::Node;
    Evacuation = "evacuation" => EventClass::Info, Origin::Node;
    EventsDropped = "events_dropped" => EventClass::Paged, Origin::Node;
    Firewall = "firewall" => EventClass::Info, Origin::Node;
    Gc = "gc" => EventClass::Info, Origin::Node;
    // a server does not know which keys of the metadata group were given out, or could not write it down
    GroupKeys = "group_keys" => EventClass::Info, Origin::Node;
    Hardware = "hardware" => EventClass::Info, Origin::Node;
    Heartbeat = "heartbeat" => EventClass::Info, Origin::Node;
    // a secondary statement of the heartbeat failed three beats in a row (once per spell); the page
    // it deserves is AR3-6's (B30-N-ALERTS), the kind is here so the node can say it
    HeartbeatSignal = "heartbeat_signal" => EventClass::Info, Origin::Node;
    Http = "http" => EventClass::Info, Origin::Node;
    Ingest = "ingest" => EventClass::Info, Origin::Node;
    Integrity = "integrity" => EventClass::Info, Origin::Node;
    Inventory = "inventory" => EventClass::Info, Origin::Node;
    Iroh = "iroh" => EventClass::Info, Origin::Node;
    Kernel = "kernel" => EventClass::Info, Origin::Node;
    Kmsg = "kmsg" => EventClass::Info, Origin::Node;
    Leader = "leader" => EventClass::Info, Origin::Node;
    LeaderJobs = "leader_jobs" => EventClass::Info, Origin::Node;
    Limits = "limits" => EventClass::Info, Origin::Node;
    Liveness = "liveness" => EventClass::Info, Origin::Node;
    // at its start, s3d says which locks it has closed on itself
    Locks = "locks" => EventClass::Info, Origin::Node;
    Log = "log" => EventClass::Info, Origin::Node;
    Map = "map" => EventClass::Info, Origin::Node;
    MapRefused = "map_refused" => EventClass::Paged, Origin::Node;
    MasterTrust = "master_trust" => EventClass::Info, Origin::Node;
    Membership = "membership" => EventClass::Info, Origin::Node;
    Memory = "memory" => EventClass::Info, Origin::Node;
    Meta = "meta" => EventClass::Info, Origin::Node;
    MetaCorrupt = "meta_corrupt" => EventClass::Paged, Origin::Node;
    MetaReadBudget = "meta_read_budget" => EventClass::Info, Origin::Node;
    MetaRestored = "meta_restored" => EventClass::Info, Origin::Node;
    // the door for azlin/1: it is open, a credential was refused, an answer broke off
    Native = "native" => EventClass::Info, Origin::Node;
    Offsite = "offsite" => EventClass::Info, Origin::Node;
    OffsiteError = "offsite_error" => EventClass::Info, Origin::Node;
    OffsiteGap = "offsite_gap" => EventClass::Paged, Origin::Node;
    OffsiteLag = "offsite_lag" => EventClass::Paged, Origin::Node;
    OffsiteMissing = "offsite_missing" => EventClass::Paged, Origin::Node;
    // many purged versions wait to leave the copy (REVIEW28 B4-5, X-DELTA-NODE-DATA-1)
    OffsitePurgeBurst = "offsite_purge_burst" => EventClass::Paged, Origin::Node;
    OffsiteRepair = "offsite_repair" => EventClass::Info, Origin::Node;
    // the copy's newest snapshot is older than a restore may call whole while the node applies entries (X-DELTA-NODE5-12)
    OffsiteSnapshotStale = "offsite_snapshot_stale" => EventClass::Paged, Origin::Node;
    // versions the copier set aside for hours: the copy lacks them (REVIEW28 B4-3, X-DELTA-NODE-DATA-1)
    OffsiteUnreadable = "offsite_unreadable" => EventClass::Paged, Origin::Node;
    Panic = "panic" => EventClass::Info, Origin::Node;
    Persist = "persist" => EventClass::Info, Origin::Node;
    PgAtRisk = "pg_at_risk" => EventClass::Paged, Origin::Node;
    PgCheck = "pg_check" => EventClass::Info, Origin::Node;
    PgEngine = "pg_engine" => EventClass::Info, Origin::Node;
    PgRepair = "pg_repair" => EventClass::Info, Origin::Node;
    PieceLost = "piece_lost" => EventClass::Paged, Origin::Node;
    PieceMissing = "piece_missing" => EventClass::Info, Origin::Node;
    PieceWrite = "piece_write" => EventClass::Info, Origin::Node;
    Placed = "placed" => EventClass::Info, Origin::Node;
    Raft = "raft" => EventClass::Info, Origin::Node;
    RaftSnapshot = "raft_snapshot" => EventClass::Info, Origin::Node;
    Rebalance = "rebalance" => EventClass::Info, Origin::Node;
    RebalanceFailed = "rebalance_failed" => EventClass::Info, Origin::Node;
    ReceiptRefused = "receipt_refused" => EventClass::Info, Origin::Node;
    Remote = "remote" => EventClass::Info, Origin::Node;
    Repair = "repair" => EventClass::Info, Origin::Node;
    RepairFinished = "repair_finished" => EventClass::Info, Origin::Node;
    RepairStarted = "repair_started" => EventClass::Info, Origin::Node;
    RequestError = "request_error" => EventClass::Info, Origin::Node;
    Restore = "restore" => EventClass::Info, Origin::Node;
    // a restore request row that does not verify: a node token wrote it or edited a signed column, and nothing was run for it (X-DELTA-OFFSITE4-7)
    RestoreAltered = "restore_altered" => EventClass::Paged, Origin::Node;
    // the token server's tick: requests older than the restore reach that nobody reported on (ARCH29 9.11.5, R14); the page `restore-unreported` reads it
    RestoreUnreported = "restore_unreported" => EventClass::OwnQuery, Origin::ControlPlane;
    Retention = "retention" => EventClass::Info, Origin::Node;
    // a table or column this release reads is missing from the control database (`azctl schema apply`): the work that reads it waits (X-AR3-N6)
    SchemaBehind = "schema_behind" => EventClass::Paged, Origin::Node;
    Scrub = "scrub" => EventClass::Info, Origin::Node;
    ScrubFinding = "scrub_finding" => EventClass::Info, Origin::Node;
    ShardCorrupt = "shard_corrupt" => EventClass::Info, Origin::Node;
    ShardDisk = "shard_disk" => EventClass::Info, Origin::Node;
    ShardForgotten = "shard_forgotten" => EventClass::Info, Origin::Node;
    ShardIndex = "shard_index" => EventClass::Info, Origin::Node;
    ShardIndexOnHdd = "shard_index_on_hdd" => EventClass::Info, Origin::Node;
    ShardMissing = "shard_missing" => EventClass::Info, Origin::Node;
    ShardVoid = "shard_void" => EventClass::Info, Origin::Node;
    ShardVolume = "shard_volume" => EventClass::Info, Origin::Node;
    ShardWrong = "shard_wrong" => EventClass::Info, Origin::Node;
    Shards = "shards" => EventClass::Info, Origin::Node;
    Shutdown = "shutdown" => EventClass::Info, Origin::Node;
    Started = "started" => EventClass::Info, Origin::Node;
    Status = "status" => EventClass::Info, Origin::Node;
    StoreRecovered = "store_recovered" => EventClass::Info, Origin::Node;
    Tls = "tls" => EventClass::Info, Origin::Node;
    TlsExpired = "tls_expired" => EventClass::Paged, Origin::Node;
    TlsPin = "tls_pin" => EventClass::Paged, Origin::Node;
    Unseal = "unseal" => EventClass::Info, Origin::Node;
    Upgrade = "upgrade" => EventClass::Info, Origin::Node;
    Vswitch = "vswitch" => EventClass::Info, Origin::Node;
    // the operator's signed orders about accounts and keys, read by the leader of the metadata group: a row that he did not sign, an order that
    // was not carried out, or more than 20 in an hour that take something away
    OperatorOrders = "operator_orders" => EventClass::Paged, Origin::Node;
    OperatorCredential = "operator_credential" => EventClass::OwnQuery, Origin::ControlPlane;
    LockdownPending = "lockdown_pending" => EventClass::Info, Origin::ControlPlane;
    Platform = "platform" => EventClass::Info, Origin::Node;
    S3 = "s3" => EventClass::Info, Origin::Node;
}

impl EventKind {
    /// The kind of wire name `s`; None for a name no one emits.
    pub fn parse(s: &str) -> Option<EventKind> {
        EventKind::ALL.iter().copied().find(|k| k.as_str() == s)
    }

    /// The kinds of `class`, as their wire names.
    pub fn of_class(class: EventClass) -> Vec<&'static str> {
        EventKind::ALL
            .iter()
            .filter(|k| k.class() == class)
            .map(|k| k.as_str())
            .collect()
    }
}

impl std::fmt::Display for EventKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
