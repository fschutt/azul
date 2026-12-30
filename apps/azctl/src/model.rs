//! The documents `azctl --json` prints (iso/docs/AZCTL-JSON.md, contract 1), as serde structs -
//! plain Rust, no azul types.
//!
//! [`parse`] turns a command's stdout and exit code into a [`Parsed`]: a [`Document`] (a
//! result or an action; `findings` when azctl exited nonzero without an `error`), an error
//! document's [`Failure`], or [`Parsed::Bad`] when the output is no document of contract 1.
//! Every struct takes missing fields as their defaults and ignores unknown ones: the contract
//! may grow fields without breaking AzCtl.

use crate::l10n::{t_args, Arg};
use serde::Deserialize;
use serde_json::Value;

/// The contract version AzCtl reads: the one the library writes.
pub const CONTRACT: u32 = azctl::api::CONTRACT;

/// The envelope of every document.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Head {
    pub contract: u32,
    pub command: Option<String>,
    pub env: Option<String>,
    pub at: i64,
}

/// An error document's `error`, with its envelope.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Failure {
    pub head: Head,
    pub kind: String,
    pub message: String,
    /// What a run that stopped halfway had changed (AZCTL-JSON.md: `completed`).
    pub completed: Vec<String>,
    /// The command that finishes it (`next`).
    pub next: Option<String>,
    /// Who did not answer or refused (`peer`, the library's [`azctl::api::Peer`]) and where
    /// (`address`): the banner's words come from them.
    pub peer: Option<azctl::api::Peer>,
    pub address: Option<String>,
}

/// A result or action document.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub head: Head,
    pub body: Body,
    /// azctl exited nonzero but printed its document: what it found is the news.
    pub findings: bool,
}

/// What a command's stdout was. Short-lived (one per fetch, then stored in its slot), so the
/// document is not boxed.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Parsed {
    Doc(Document),
    Error(Failure),
    /// No document of this contract (the text says what was there).
    Bad(String),
}

/// One document's body, by its command.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    Status(StatusDoc),
    /// What a call of the Go-live page's screens answered (crate::golive), a change's action
    /// document aside (that one is an [`Body::Action`]).
    GoLive(Box<crate::golive::Reply>),
    /// `dev settings`: the local settings as Settings > Local testing shows them.
    LocalReport(azctl::localcfg::LocalReport),
    Connections(ConnectionsDoc),
    Capacity(CapacityDoc),
    Logs(LogsDoc),
    Trace(TraceDoc),
    Disks(DisksDoc),
    DiskStatus(DiskStatusDoc),
    Net(NetDoc),
    Speed(SpeedDoc),
    SelfTest(SelfTestDoc),
    Reports(ReportsDoc),
    ReportShow(ReportShowDoc),
    IncidentList(IncidentListDoc),
    IncidentDrive(IncidentDriveDoc),
    LinkList(LinkListDoc),
    Payments(PaymentsDoc),
    PaymentShow(PaymentShowDoc),
    /// `payments cash show <code>` (CONTRACT cash v1).
    CashShow(CashShowDoc),
    Authority(AuthorityDoc),
    AuthorityShow(AuthorityShowDoc),
    RolloutStatus(RolloutStatusDoc),
    SecretsStatus(SecretsStatusDoc),
    SecretsList(SecretsListDoc),
    /// `providers status`: every server provider's servers next to ours (the library's struct).
    Providers(azctl::api::ProvidersStatusDoc),
    Config(ConfigDoc),
    DevStatus(DevStatusDoc),
    /// `dev stack status`: each part of the local stack (the library's struct, azctl::api).
    StackStatus(azctl::api::StackStatus),
    DevKeys(DevKeysDoc),
    DevLogs(DevLogsDoc),
    /// `finance ...` (crate::finance).
    Finance(Box<crate::finance::FinanceBody>),
    /// `prices show`, `prices compute`, `prices plan` (crate::prices).
    Prices(Box<crate::prices::PricesBody>),
    Action(ActionDoc),
    /// `audit`: the operator's actions (`rollout_log`).
    Audit(AuditDoc),
    /// `drives bans`.
    Bans(BansDoc),
    /// `payments cash list`: cash checkouts waiting for their money.
    CashList(CashListDoc),
    /// `voucher list`.
    Vouchers(VouchersDoc),
    /// `cert status`: the certificates, the failover domain's, the renewal job.
    CertStatus(CertStatusDoc),
    /// `dns failover status` (D36).
    Failover(FailoverDoc),
    /// `node-config` (no arguments): the runtime knobs.
    NodeConfig(KnobsDoc),
    /// `bucket list`.
    Buckets(BucketsDoc),
    /// `node logs <node> [--boot]` (RINIT17): a node's log lines, or its boots.
    NodeLogs(NodeLogsDoc),
    /// `block placement` (RCLUSTER17): where each block's nodes stand.
    Placement(PlacementDoc),
    /// `dns check`: which of the failover domain's DNS provider's APIs answers its token.
    DnsCheck(crate::netops::DnsCheckDoc),
    /// `firewall status`: what stands in front of every node.
    Firewall(crate::netops::FirewallDoc),
    /// `image list` (the library's struct, azctl::api).
    Images(ImagesDoc),
    /// `alerts silence list` (the library's struct, azctl::api).
    Silences(azctl::api::SilencesDoc),
    /// `profile list`.
    Profiles(ProfilesDoc),
    /// `release key status`.
    ReleaseKey(ReleaseKeyDoc),
    /// `approvers list`.
    Approvers(ApproversDoc),
    /// `locate object` and `locate chunk`.
    Locate(LocateDoc),
    /// `locate disk`.
    LocateDisk(LocateDiskDoc),
    /// `vswitch status`: every node's row and VLAN.
    Vswitch(crate::netops::VswitchDoc),
    /// `dns stale`: the names each node serves from a stale answer.
    DnsStale(crate::netops::StaleDoc),
    /// `alerts list`: the watcher's open alerts, mutes and history.
    Alerts(crate::alerts::AlertsDoc),
    /// `map show`, `map plan`, `map progress`, `server status`, `server confirm`
    /// (crate::servers).
    Servers(Box<crate::servers::ServersBody>),
    /// `check`, `repair status` (crate::health).
    Health(Box<crate::health::HealthDoc>),
    /// `dev rebalance`: how the local environment's data moves (the library's struct); also the
    /// cluster-map editor's look at the moves after a change.
    Rebalance(azctl::api::RebalanceDoc),
    /// What the Setup page reads (crate::setup::calls): the setup status and its screens' own.
    Setup(Box<crate::setup::calls::SetupBody>),
    /// The cluster-map editor's view and its preview (crate::mapedit).
    MapEditor(Box<crate::mapedit::MapBody>),
    /// A command AzCtl shows as it came (a document of a command it has no page for).
    Other(Value),
}

// ==== status ====

// `status` is the library's own struct (azctl::api), the same the CLI prints as JSON: the
// Overview gets it typed from `azctl::api::status`, or reads it from a document.
pub use azctl::api::{BlockStatus, LiveStatus as NodeLive, NodeRow as NodeStatus, OpenPage, StatusDoc};

// ==== connections ====

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ConnectionsDoc {
    pub control_url: String,
    pub drives: DriveCounts,
    pub members: MemberCounts,
    pub devices: DeviceCounts,
    pub nodes: Vec<NodeConnections>,
    pub lb: LbConnections,
    pub s3_connections: Option<i64>,
    /// The drive pool per tier (D37).
    pub pool: Vec<PoolTier>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PoolTier {
    pub tier: String,
    pub slots: i64,
    pub oldest_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DriveCounts {
    pub total: i64,
    pub active: i64,
    pub read_only: i64,
    pub cancelled: i64,
    pub locked_down: i64,
    pub signups_24h: i64,
    pub cancellations_24h: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MemberCounts {
    pub total: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DeviceCounts {
    pub total: i64,
    pub active_1h: i64,
    pub active_24h: i64,
    pub active_30d: i64,
    pub revoked: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeConnections {
    pub name: String,
    pub block: String,
    pub reachable: bool,
    pub s3_connections: Option<i64>,
    /// None when the node did not answer.
    pub requests: Option<i64>,
    pub errors: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LbConnections {
    /// `dev-lb` | `cloudflare` | `none`.
    pub source: String,
    pub connections: Option<i64>,
    /// None where the source keeps no counts (Cloudflare's DNS-only balancer, none).
    pub backends: Option<i64>,
    pub healthy: Option<i64>,
    pub note: Option<String>,
}

// ==== capacity ====

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CapacityDoc {
    pub thresholds: Thresholds,
    pub blocks: Vec<BlockCapacity>,
    pub suggestions: Vec<Suggestion>,
    /// The cold archive per block (D58).
    pub cold: Vec<ColdBlock>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ColdBlock {
    pub block: String,
    pub bundles: i64,
    pub bytes: i64,
    pub pending: i64,
    pub last_upload_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Thresholds {
    pub fill_target: f64,
    pub warn: f64,
    pub order: f64,
    pub stop_placing: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BlockCapacity {
    pub name: String,
    pub id: i64,
    pub k: u32,
    pub m: u32,
    pub backend: String,
    pub nodes: i64,
    pub fill: f64,
    pub used_bytes: i64,
    pub total_bytes: i64,
    pub sellable_bytes: i64,
    pub quota_sold_bytes: i64,
    pub growth_bytes_per_day: f64,
    /// `YYYY-MM-DD`, `now`, or none (no growth data).
    pub order_by: Option<String>,
    /// `ok` | `warn` | `order` | `stop_placing`.
    pub level: String,
    pub flag: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Suggestion {
    pub block: String,
    pub level: String,
    pub message: String,
    /// The azctl arguments that act on it (run with `--dry-run` first).
    pub command: Vec<String>,
}

// ==== logs and trace ====

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LogsDoc {
    pub since_secs: i64,
    pub node: Option<String>,
    pub level: Option<String>,
    pub rollups: Vec<LogRollup>,
    pub events: Vec<LogEvent>,
    pub ring: Option<LogRing>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LogEvent {
    pub id: Option<i64>,
    /// When it happened (in a `--follow` line: its `event_at`).
    pub at: i64,
    pub node: String,
    pub level: String,
    pub kind: String,
    pub message: String,
    pub count: i64,
    /// `events` | `archive`.
    pub source: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LogRollup {
    pub day: String,
    pub node: String,
    pub level: String,
    pub kind: String,
    pub count: i64,
    pub sample: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LogRing {
    pub node: String,
    pub lines: Vec<String>,
    pub error: Option<String>,
}

/// One line of `logs --follow`.
#[derive(Debug, Clone, PartialEq)]
pub enum FollowLine {
    Event(LogEvent),
    Rollup(LogRollup),
    Error(Failure),
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct TraceDoc {
    pub request_id: String,
    pub events: Vec<TraceEvent>,
    pub ring: Vec<TraceRingLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct TraceEvent {
    pub at: i64,
    pub node: String,
    pub level: String,
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct TraceRingLine {
    pub node: String,
    pub line: String,
}

// ==== disks ====

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DisksDoc {
    pub disks: Vec<DiskHealth>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskHealth {
    pub node: String,
    pub node_id: i64,
    pub disk: String,
    /// `failed` | `unhealthy` | `ok`.
    pub state: String,
    /// SMART 197 and 5; none when the disk did not report them (K5: an unknown count is shown as
    /// unknown, never as 0).
    pub pending: Option<i64>,
    pub reallocated: Option<i64>,
    pub temp_c: Option<i64>,
    pub power_on_hours: Option<i64>,
    pub io_errors: i64,
    pub at: i64,
    pub score: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskStatusDoc {
    pub node: String,
    pub disks: Vec<NodeDisk>,
    pub evacuations: Vec<Evacuation>,
    pub evacuated: Vec<String>,
    pub rebalancing: bool,
    pub last_rebalance: Option<Rebalance>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeDisk {
    pub label: String,
    pub used: i64,
    pub total: i64,
    pub failed: bool,
    pub evacuating: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Evacuation {
    pub label: String,
    pub state: String,
    pub moved: i64,
    pub bytes: i64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Rebalance {
    pub state: String,
    pub moved: i64,
    pub bytes: i64,
}

// ==== net, speed, selftest ====

/// A probe: `ok`, how long it took, what went wrong.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Probe {
    pub ok: bool,
    pub ms: Option<f64>,
    pub error: Option<String>,
    /// The HTTP status (`health`, `admin`).
    pub status: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NetDoc {
    pub domain: String,
    pub names: Vec<NetName>,
    pub reverse: Vec<NetReverse>,
    pub nodes: Vec<NetNode>,
    pub endpoints: Vec<NetEndpoint>,
    pub ok: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NetName {
    pub name: String,
    pub kind: String,
    pub block: Option<String>,
    pub node: Option<String>,
    pub expected: Vec<String>,
    pub cloudflare: Option<CloudflareRecords>,
    pub resolver: Option<ResolverAnswer>,
    pub ok: bool,
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CloudflareRecords {
    pub records: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ResolverAnswer {
    pub addrs: Vec<String>,
    pub ms: Option<f64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NetReverse {
    pub ip: String,
    pub expected: String,
    pub ptr: Vec<String>,
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NetNode {
    pub name: String,
    pub block: String,
    pub public_url: String,
    pub host: String,
    pub port: i64,
    pub ping: Option<Probe>,
    pub tcp: Probe,
    pub health: Probe,
    pub admin: Probe,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NetEndpoint {
    pub block: String,
    pub url: String,
    pub tcp: Probe,
    pub health: Probe,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SpeedDoc {
    pub size: i64,
    pub count: i64,
    pub bucket: String,
    pub results: Vec<SpeedResult>,
    pub ok: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SpeedResult {
    pub target: String,
    /// `endpoint` | `node`.
    pub kind: String,
    pub block: String,
    pub node: Option<String>,
    pub url: String,
    pub upload_bytes: i64,
    pub upload_secs: f64,
    pub upload_bytes_per_sec: f64,
    pub download_bytes: i64,
    pub download_secs: f64,
    pub download_bytes_per_sec: f64,
    pub first_byte_ms: Option<f64>,
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SelfTestDoc {
    pub bucket: String,
    pub key: String,
    pub size: i64,
    pub blake3: String,
    pub targets: Vec<SelfTestTarget>,
    pub ok: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SelfTestTarget {
    pub target: String,
    pub kind: String,
    pub block: String,
    pub node: Option<String>,
    pub url: String,
    pub steps: Vec<SelfTestStep>,
    pub ok: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SelfTestStep {
    pub step: String,
    pub ok: bool,
    pub ms: Option<f64>,
    pub detail: String,
}

// ==== customers: reports, incidents, link blocks ====

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ReportsDoc {
    pub all: bool,
    pub reports: Vec<Report>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Report {
    pub id: i64,
    pub received_at: i64,
    pub url: String,
    pub link_id: Option<String>,
    pub reason: String,
    pub category: String,
    pub reporter_name: Option<String>,
    pub reporter_email: Option<String>,
    /// `open` | `actioned` | `rejected`.
    pub status: String,
    pub decided_at: Option<i64>,
    pub decision: Option<String>,
    pub statement_sent_at: Option<i64>,
    pub appeal_at: Option<i64>,
    pub appeal_decision: Option<String>,
    /// Only in `reports show`.
    pub has_key_material: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ReportShowDoc {
    pub report: Report,
    pub link: Option<PublicLink>,
    pub link_blocks: Vec<ReportLinkBlock>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PublicLink {
    pub id: String,
    pub bucket: String,
    pub object_key: String,
    pub expires_at: Option<i64>,
    pub downloads: i64,
    pub created_at: i64,
    pub revoked_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ReportLinkBlock {
    pub id: i64,
    pub reason: String,
    pub created_at: i64,
    pub lifted_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct IncidentListDoc {
    pub days: i64,
    pub lockdowns: Vec<Lockdown>,
    pub revocations: Vec<RevocationRow>,
    pub restores: Vec<RestoreRow>,
    pub token_reuse: Vec<TokenReuse>,
    pub client_errors: Vec<ClientError>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Lockdown {
    /// In `incident list` (the drive's own document has none).
    pub drive: Option<String>,
    pub at: i64,
    pub action: String,
    pub authorized_by: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RevocationRow {
    pub drive: Option<String>,
    pub member: Option<String>,
    pub not_before: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RestoreRow {
    pub id: i64,
    pub bucket: Option<String>,
    pub prefix: Option<String>,
    pub as_of: Option<i64>,
    pub status: String,
    pub requested_at: i64,
    pub done_at: Option<i64>,
    pub objects: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct TokenReuse {
    pub drive: Option<String>,
    pub family: Option<String>,
    pub member: String,
    pub revoked_at: i64,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ClientError {
    pub day: String,
    pub code: String,
    pub app_version: String,
    pub os: String,
    pub block: Option<String>,
    pub count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct IncidentDriveDoc {
    pub drive: DriveRow,
    /// A paid drive's pick-ups (CASHBAN17).
    pub claims: Option<ClaimState>,
    /// How many recovery keys can lock it down (never a key).
    pub recovery_keys: RecoveryKeys,
    pub lockdown_log: Vec<Lockdown>,
    pub members: Vec<MemberRow>,
    pub revocations: Vec<RevocationRow>,
    pub revoked_token_families: Vec<TokenReuse>,
    pub restores: Vec<RestoreRow>,
    /// The restores announced to the bucket's devices, newest first.
    pub restore_announcements: Vec<RestoreAnnouncement>,
    /// The folders the drive shares and the shares it took, newest first.
    pub shares: Vec<DriveShare>,
    pub events: Vec<DriveEvent>,
}

/// One share of a drive (`incident drive`'s `shares`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DriveShare {
    pub id: String,
    pub owner: String,
    pub grantee: String,
    pub prefix: String,
    pub perms: String,
    pub cap_bytes: i64,
    pub created_at: i64,
    pub accepted_at: Option<i64>,
    pub revoked_at: Option<i64>,
    pub verified: bool,
}

/// One restore announcement of a drive's bucket (`incident drive`'s `restore_announcements`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RestoreAnnouncement {
    pub epoch: i64,
    pub kind: String,
    pub as_of: Option<i64>,
    pub prefix: String,
    pub announced_at: i64,
    pub announced_by: String,
    /// Signed by a generation the keychain holds: only those reach the devices.
    pub verified: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ClaimState {
    pub used: i64,
    pub max: i64,
    pub until: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RecoveryKeys {
    pub count: i64,
    pub legacy: bool,
    pub newest_created_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DriveRow {
    pub id: String,
    pub bucket: String,
    pub block_id: i64,
    pub tier: String,
    pub status: String,
    pub created_at: i64,
    pub lockdown_at: Option<i64>,
    pub lockdown_by: Option<String>,
    pub lockdown_pending_until: Option<i64>,
    /// A ban (CONTRACT ban v1): the reason the app shows, the end of its grace.
    pub ban_reason: Option<String>,
    pub ban_until: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MemberRow {
    pub member: String,
    pub role: String,
    pub added_at: i64,
    pub removed_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DriveEvent {
    pub node_id: i64,
    pub at: i64,
    pub level: String,
    pub kind: String,
    pub message: String,
    pub count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LinkListDoc {
    pub blocks: Vec<LinkBlockRow>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LinkBlockRow {
    pub id: i64,
    pub bucket: String,
    pub link_id: Option<String>,
    pub object_key: Option<String>,
    pub reason: String,
    pub report_id: Option<i64>,
    pub created_at: i64,
    pub lifted_at: Option<i64>,
}

// ==== customers: payment events, authority requests ====

/// `payments list`: payment events (never a drive: payer and drive are unlinkable, D37).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PaymentsDoc {
    /// Every kind, not only the reversals.
    pub all: bool,
    /// The one kind asked for (`--kind`).
    pub kind: Option<String>,
    pub days: i64,
    pub events: Vec<PaymentEvent>,
    pub summary: PaymentSummary,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PaymentEvent {
    pub id: i64,
    pub at: i64,
    pub checkout_id: String,
    /// `paid` | `declined` | `sepa_return` | `chargeback` | `refund`.
    pub kind: String,
    /// In the minor unit of `currency`.
    pub amount_cents: i64,
    /// The checkout's currency; none from an azctl before it (euros then). ARCH27 K8-13.
    pub currency: Option<String>,
    pub vat_country: Option<String>,
    pub provider_ref: Option<String>,
    pub reason: Option<String>,
    /// What was done about it (`accepted: ...`, `stop issuing tokens for this mandate`).
    pub action: Option<String>,
    /// A reversal nobody acted on yet.
    pub open: bool,
    pub tier: Option<String>,
    pub method: Option<String>,
    pub mandate_ref: Option<String>,
    pub checkout_status: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PaymentSummary {
    pub open: i64,
    pub reversals: i64,
    /// The euros reversed.
    pub reversed_cents: i64,
    /// What was reversed, per currency (ARCH27 K8-13).
    pub reversed: Vec<MoneyAmount>,
}

/// An amount in the minor unit of a named currency.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MoneyAmount {
    pub minor: i64,
    pub currency: String,
}

/// `payments show <id>`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PaymentShowDoc {
    pub event: PaymentEvent,
    pub checkout: Option<Checkout>,
    pub checkout_events: Vec<CheckoutEvent>,
    pub mandate: Option<Mandate>,
    /// What applies now: `accept`, `stop-mandate`.
    pub actions: Vec<String>,
    /// The plan's rules for the operator, as sentences.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Checkout {
    pub id: String,
    pub tier: String,
    pub method: String,
    pub months: i64,
    /// In the minor unit of `currency`.
    pub amount_cents: i64,
    pub currency: Option<String>,
    pub vat_country: Option<String>,
    /// `pending` | `approved` | `declined` | `reversed`.
    pub status: String,
    pub created_at: i64,
    pub approved_at: Option<i64>,
    pub tokens_issued: i64,
    pub mandate_ref: Option<String>,
    pub provider_ref: Option<String>,
}

/// `payments cash show <code>`: a customer's activation code read and checked (CONTRACT cash v1).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CashShowDoc {
    pub code: String,
    /// It decoded.
    pub reads: bool,
    /// Why it did not.
    pub error: Option<String>,
    pub checkout_id: Option<String>,
    pub amount_cents: Option<i64>,
    pub currency: Option<String>,
    /// `ok` | `wrong` (a typo, or another server's code) | `unchecked` (no cash key).
    pub mac: String,
    pub checkout: Option<CashCheckout>,
    pub amount_matches: Option<bool>,
    /// `awaiting_cash` | `approved` | `rejected` | `expired`.
    pub status: Option<String>,
    pub expires_at: Option<String>,
    /// No problems: activate and reject may run.
    pub can_activate: bool,
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CashCheckout {
    pub id: String,
    pub status: String,
    pub method: String,
    pub tier: String,
    pub months: i64,
    pub amount_cents: i64,
    pub created_at: i64,
    pub vat_country: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CheckoutEvent {
    pub id: i64,
    pub at: i64,
    pub kind: String,
    pub amount_cents: i64,
    pub action: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Mandate {
    #[serde(rename = "ref")]
    pub reference: String,
    pub checkouts: i64,
    pub reversals: i64,
    pub stopped: bool,
}

/// `authority list`: requests of police, prosecutors and courts.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AuthorityDoc {
    /// The answered ones too.
    pub all: bool,
    pub requests: Vec<AuthorityRequest>,
    pub summary: AuthoritySummary,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AuthorityRequest {
    pub id: i64,
    pub received_at: i64,
    pub authority: String,
    pub legal_basis: String,
    /// What was asked for (drive / link / object ids).
    pub scope: String,
    pub deadline: Option<i64>,
    pub gag_order: bool,
    pub decision: Option<String>,
    /// What was handed over.
    pub provided: Option<String>,
    pub responded_at: Option<i64>,
    pub notes: Option<String>,
    /// `open` | `overdue` | `answered`.
    pub status: String,
    /// Whole days until the deadline (negative when overdue); none without a deadline or once
    /// answered.
    pub days_left: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AuthoritySummary {
    pub open: i64,
    pub overdue: i64,
    pub answered: i64,
}

/// `authority show <id>`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AuthorityShowDoc {
    pub request: AuthorityRequest,
    /// What we hold for each id of the scope.
    pub holdings: Vec<Holding>,
    /// The plan's legal notes, as sentences.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Holding {
    pub id: String,
    /// `drive` | `bucket` | `link` | `unknown`.
    pub kind: String,
    pub exists: bool,
    /// What exists (none when nothing does): names and values as azctl prints them.
    pub facts: Option<std::collections::BTreeMap<String, Value>>,
}

// ==== releases ====

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RolloutStatusDoc {
    pub halted: bool,
    pub blocks: Vec<RolloutBlock>,
    pub recent: Vec<RolloutLogRow>,
    pub releases: Vec<ReleaseRow>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RolloutBlock {
    pub name: String,
    pub nodes: Vec<RolloutNode>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RolloutNode {
    pub name: String,
    pub running: Option<String>,
    pub desired: Option<String>,
    pub pending: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RolloutLogRow {
    pub at: i64,
    pub action: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ReleaseRow {
    pub version: String,
    pub created_at: i64,
    pub targets: Vec<String>,
}

// ==== keys and secrets ====

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SecretsStatusDoc {
    pub keychain: String,
    pub repo: Option<String>,
    pub repo_error: Option<String>,
    pub token_master: TokenMaster,
    /// Why no server and no cluster is listed: this computer has no token master to check their rows
    /// with. The lists are empty then, which says nothing about the servers.
    pub rows_error: Option<String>,
    /// The token-master generations (`master_generations`), oldest first.
    pub generations: Vec<Generation>,
    pub jwt_seed: Presence,
    pub node_admin_tokens: Vec<NodeAdminToken>,
    /// What every node trusts (its `/admin/status`).
    pub node_trust: Vec<NodeTrust>,
    pub block_secrets: Vec<BlockSecrets>,
    pub issuer_keys: Vec<IssuerKey>,
    pub issuer_year: i64,
    pub issuer_year_complete: bool,
    pub access_keys: AccessKeys,
    pub repo_files: Vec<RepoFile>,
    /// Every node's Turso token: when it ends, and the renewal sealed for it.
    pub node_tokens: Vec<NodeTokenEnd>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeTokenEnd {
    pub node: String,
    pub in_use_until: Option<i64>,
    pub next_until: Option<i64>,
    pub days_left: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct TokenMaster {
    pub present: bool,
    pub rotated_at: Option<i64>,
    /// The generation of the keychain's master (none without one, or from an older azctl).
    pub generation: Option<i64>,
    /// An unfinished rotation left the next master in the keychain.
    pub pending: bool,
}

/// One token-master generation.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Generation {
    pub gen: i64,
    /// The first 8 hex characters of SHA-256 of the public key.
    pub key_id: String,
    pub vouched_by: Option<i64>,
    /// None for the root.
    pub vouch_ok: Option<bool>,
    pub activated_at: i64,
    pub retires_at: Option<i64>,
    /// `active` | `retiring` | `retired` | `refused`.
    pub state: String,
}

/// What one node trusts.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeTrust {
    pub node: String,
    /// `legacy` | `tofu` | `pinned` | `anchored` ("" when the node did not answer).
    pub mode: String,
    pub trusted: Vec<i64>,
    pub newest: Option<i64>,
    pub refused: Vec<Refusal>,
    pub error: Option<String>,
}

/// A generation a node refused, and why.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Refusal {
    pub gen: i64,
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Presence {
    pub present: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeAdminToken {
    pub node: String,
    pub present: bool,
    /// An unfinished rotation left a second token for the node in the keychain.
    pub pending: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BlockSecrets {
    pub block: String,
    /// Epoch numbers (the generation stripped from the word).
    pub epochs: Vec<i64>,
    /// The generations with sealed rows for the block.
    pub generations: Vec<i64>,
    pub valid_until: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct IssuerKey {
    pub tier: String,
    pub year: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AccessKeys {
    pub active: i64,
    pub expiring_14d: Vec<ExpiringKey>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ExpiringKey {
    pub id: String,
    pub bucket: String,
    pub expires_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RepoFile {
    pub path: String,
    /// In `secrets list`.
    pub env: Option<String>,
    pub changed_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SecretsListDoc {
    pub repo: String,
    pub files: Vec<RepoFile>,
    /// Why the store's history could not be read (the files then have no `changed_at`).
    pub history_error: Option<String>,
}

// ==== settings: config show, dev status ====

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ConfigDoc {
    pub default_env: String,
    pub config_path: String,
    pub keychain: String,
    pub envs: std::collections::BTreeMap<String, EnvConfig>,
    pub secrets: SecretsConfig,
    pub effective: Effective,
    /// The effective environment's providers with their types' capabilities and choices.
    pub providers: Vec<azctl::api::ProviderView>,
    pub dev: Option<DevSummary>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct EnvConfig {
    pub turso_url: Option<String>,
    pub domain: Option<String>,
    pub failover_domain: Option<String>,
    /// The provider that keeps the failover domain's zone (none: the only one that keeps DNS
    /// records).
    pub failover_dns: Option<String>,
    pub cloudflare_zone: Option<String>,
    pub token_server: Option<String>,
    pub healthchecks_ping: Option<String>,
    pub admin_port: Option<i64>,
    pub dns: Vec<String>,
    pub ntp: Vec<String>,
    /// The environment's providers by name: a type and its fields that are no secrets.
    pub providers: std::collections::BTreeMap<String, ProviderEntry>,
}

/// A provider as `config show` lists it (ctl.toml's `[envs.<env>.providers.<name>]`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ProviderEntry {
    /// The provider type's id.
    #[serde(rename = "type")]
    pub kind: String,
    /// Its fields that are no secrets.
    #[serde(flatten)]
    pub fields: std::collections::BTreeMap<String, String>,
}

impl ProviderEntry {
    /// Its type's schema (none: a type this AzCtl does not know).
    #[must_use]
    pub fn schema(&self) -> Option<&'static azctl::api::ProviderType> {
        azctl::api::provider_types().into_iter().find(|t| t.id == self.kind)
    }

    /// Whether its type can do `c`.
    #[must_use]
    pub fn can(&self, c: azctl::api::Capability) -> bool {
        self.schema().is_some_and(|t| t.capabilities.contains(&c))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SecretsConfig {
    pub repo: Option<String>,
    pub clone_dir: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Effective {
    pub env: String,
    pub turso_url: Option<String>,
    pub domain: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DevSummary {
    pub running: bool,
    pub control_url: String,
    pub endpoint: String,
    pub token_url: String,
    pub state_dir: String,
}

/// `dev status [--quick]`: the local environment, its processes, what the apps on this computer
/// use.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DevStatusDoc {
    /// `running` | `degraded` | `starting` | `failed` | `stopped` ("" from an older azctl).
    pub state: String,
    /// No node was asked (`--quick`).
    pub quick: bool,
    pub mode: String,
    pub layout: String,
    pub block: String,
    pub endpoint: String,
    pub control_url: String,
    pub token_url: String,
    pub relay: Option<String>,
    pub state_dir: String,
    pub nodes_up: i64,
    pub nodes_total: i64,
    /// Why the last start failed.
    pub failure: Option<String>,
    pub started_at: Option<i64>,
    pub nodes: Vec<DevNodeStatus>,
    pub services: Vec<DevService>,
    pub apps_config: Option<AppsConfig>,
    /// The preset it was started with (none: a custom layout, or an older azctl).
    pub preset: Option<String>,
    /// `block` or `v1` ("" when nothing runs, or from an older azctl): whether a server can
    /// join (Add node, the v1 store only).
    pub store: String,
    /// VM mode: its VMs take a new disk while they run (Add disk).
    pub hotplug: bool,
    pub disks_per_node: i64,
    /// VM mode: each VM's guest memory, MB (what one more server would take).
    pub vm_memory_mb: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DevNodeStatus {
    pub name: String,
    pub pid: Option<i64>,
    pub alive: bool,
    pub admin: Option<DevNodeAdmin>,
    pub error: Option<String>,
    /// Its own S3 address.
    pub url: String,
    pub admin_url: String,
    pub log: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DevNodeAdmin {
    /// The node's Raft role from its /admin/status (none before it knows).
    pub role: Option<String>,
    pub ready: bool,
    pub leader: Option<i64>,
    pub applied_index: Option<i64>,
    pub missing_pieces: Option<i64>,
    pub objects: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DevService {
    pub name: String,
    /// None: never started (the proxy without the fault proxy, the token server without one).
    pub pid: Option<i64>,
    pub alive: bool,
    pub url: Option<String>,
    pub log: String,
}

/// What the Azlin apps on this computer use: the shared Azlin config.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AppsConfig {
    /// None: `AZLIN_CONFIG=off`.
    pub path: Option<String>,
    pub exists: bool,
    pub profile: Option<String>,
    /// The token server the apps use after the file.
    pub token: String,
    /// They use the local environment (with no endpoints in the file too: their built-in profile
    /// is local).
    pub uses_local: bool,
    /// The file itself names the local environment's token server: "use local everywhere" ran.
    pub names_local: bool,
    /// The copy of the file before "use local" (what "back to default" puts back).
    pub backup: Option<String>,
    pub problem: Option<String>,
}

// ==== the local environment: dev keys, dev logs ====

/// What a hidden secret reads in `dev keys` (without `--show-secrets`).
pub const MASK: &str = "********";

/// `dev keys [--show-secrets]`: everything a client needs.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DevKeysDoc {
    pub state: String,
    pub secrets_shown: bool,
    /// None: the environment runs without a token server.
    pub token_url: Option<String>,
    pub s3_endpoint: String,
    pub region: String,
    pub path_style: bool,
    pub control_url: String,
    pub control_token_file: String,
    pub relay: Option<String>,
    pub nodes: Vec<KeyNode>,
    pub drives: Vec<TestDrive>,
    pub variables: Vec<Variable>,
    pub apps_config: AppsConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct KeyNode {
    pub name: String,
    pub s3_url: String,
    pub admin_url: String,
}

/// A test drive: a development sign-up and its long-lived S3 key.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct TestDrive {
    pub id: String,
    pub name: String,
    pub tier: String,
    pub bucket: String,
    pub endpoint: String,
    pub region: String,
    pub path_style: bool,
    pub access_key_id: String,
    /// [`MASK`] unless the secrets were asked for; a [`Secret`](azctl::api::Secret) either way, so
    /// no `Debug` of the model shows it (ARCH27 RF10).
    pub secret_access_key: azctl::api::Secret<String>,
    pub key_expires_at: i64,
    /// [`MASK`] unless the secrets were asked for.
    pub drive_token: azctl::api::Secret<String>,
    pub quota_bytes: i64,
    pub created_at: i64,
}

impl TestDrive {
    /// Whether its secrets came masked.
    #[must_use]
    pub fn masked(&self) -> bool {
        self.secret_access_key.expose() == MASK || self.drive_token.expose() == MASK
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Variable {
    pub name: String,
    pub value: String,
}

/// `dev logs`: the last lines of each process's log.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DevLogsDoc {
    pub files: Vec<DevLogFile>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DevLogFile {
    pub name: String,
    pub path: String,
    pub lines: Vec<String>,
}

// ==== the action document ====

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ActionDoc {
    pub action: String,
    pub dry_run: bool,
    pub summary: String,
    pub steps: Vec<String>,
    pub warnings: Vec<String>,
    pub costs_money: bool,
    pub destructive: bool,
    pub done: bool,
    pub details: Value,
    pub result: Value,
}

// ==== the coverage views (REVIEW-AZCTL-2026-10 "Coverage") ====

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AuditDoc {
    pub days: i64,
    pub action: Option<String>,
    pub entries: Vec<AuditEntry>,
    pub truncated: bool,
    /// The window's chain of signed rows (M13): `ok`, else where it breaks; empty from an azctl
    /// before signed rows.
    pub chain: String,
}

impl AuditDoc {
    /// Whether the chain was checked and breaks somewhere.
    #[must_use]
    pub fn chain_broken(&self) -> bool {
        !self.chain.is_empty() && self.chain != "ok"
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AuditEntry {
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub detail: Option<String>,
    /// The operator's key that signed the row; none: a row from before signed rows.
    pub key_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BansDoc {
    pub bans: Vec<BanRow>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BanRow {
    pub drive: String,
    pub bucket: String,
    pub reason: Option<String>,
    pub ban_until: i64,
    pub locked: bool,
    pub hours_left: Option<i64>,
    pub bucket_ban_until: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CashListDoc {
    pub waiting: Vec<CashWaiting>,
    pub expired: Vec<CashWaiting>,
    pub waiting_cents: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CashWaiting {
    pub checkout_id: String,
    pub tier: String,
    pub months: i64,
    pub amount_cents: i64,
    pub created_at: i64,
    pub expires_at: i64,
    pub status: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct VouchersDoc {
    pub vouchers: Vec<VoucherRow>,
    pub summary: VoucherSummary,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct VoucherRow {
    /// The code's hash (never the code).
    pub code_hash: String,
    pub tier: Option<String>,
    pub months: Option<i64>,
    pub value_cents: Option<i64>,
    pub channel: String,
    pub redeemed: bool,
    pub voided: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct VoucherSummary {
    pub issued: i64,
    pub redeemed: i64,
    pub voided: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CertStatusDoc {
    pub domain: String,
    pub names: Vec<String>,
    pub blocks: Vec<CertState>,
    pub failover: Option<DomainCerts>,
    pub schedule: Option<ScheduleState>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CertState {
    pub block: String,
    pub not_before: Option<i64>,
    pub not_after: Option<i64>,
    pub days_left: Option<i64>,
    pub due: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DomainCerts {
    pub domain: String,
    pub names: Vec<String>,
    pub blocks: Vec<CertState>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ScheduleState {
    pub installed: bool,
    pub file: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FailoverDoc {
    pub domain: String,
    pub zone_id: Option<String>,
    pub dns_token: bool,
    /// The signed node_config row's value ("" = off).
    pub node_config: Option<String>,
    pub on: bool,
    pub records_wanted: i64,
    pub records_present: Option<i64>,
    pub certs: Vec<CertState>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct KnobsDoc {
    pub knobs: Vec<Knob>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Knob {
    pub key: String,
    pub value: Option<String>,
    pub sealed_bytes: Option<i64>,
    pub version: i64,
    pub signed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BucketsDoc {
    pub buckets: Vec<BucketRow>,
    /// The buckets whose move switched and whose sweep is not done (`bucket sweep` runs it).
    pub sweeps_pending: Vec<String>,
}

impl BucketsDoc {
    /// Whether `bucket`'s move has its sweep pending: its row shows it with Finish move.
    #[must_use]
    pub fn sweep_pending(&self, bucket: &str) -> bool {
        self.sweeps_pending.iter().any(|b| b == bucket)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BucketRow {
    pub name: String,
    pub block_id: i64,
    pub quota_bytes: i64,
    pub read_only: bool,
    pub canary: bool,
    pub retention_days: i64,
    pub created_at: i64,
    pub deleted_at: Option<i64>,
    pub lockdown_until: Option<i64>,
    pub ban_until: Option<i64>,
}

/// `node logs <node>` (its lines) or `node logs <node> --boot` (its boots), RINIT17's shapes.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeLogsDoc {
    pub node: String,
    pub node_id: i64,
    pub boot_id: Option<String>,
    pub lines: Vec<NodeLogLine>,
    pub boots: Vec<NodeBoot>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeLogLine {
    pub seq: i64,
    pub at_ms: i64,
    /// `kernel` | `init` | `s3d` | `logship`.
    pub src: String,
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeBoot {
    pub boot_id: String,
    pub started_at: i64,
    pub updated_at: i64,
    pub phase: String,
    pub release: String,
    pub slot: Option<String>,
    pub upgrade: Option<String>,
    pub last_error: Option<String>,
    pub clock_ok: bool,
    pub lines: i64,
    pub dropped: i64,
}

// `block placement` (every block's) is the library's own struct (azctl::api), the same the CLI
// prints as JSON.
pub use azctl::api::{BlockPlacement, PlacementDoc, SlotPlace};

/// Every block of `status` that would not survive the loss of one datacenter: one holding more
/// than `m` of its `k + m` pieces (a node per slot), or one whose nodes' datacenters are not all
/// known. The user's production layout (4+2 over three datacenters, two pieces each) has none.
/// The words are AzCtl's own (the library's warnings are English and say the same).
#[must_use]
pub fn placement_warnings(status: &StatusDoc, placement: &PlacementDoc) -> Vec<String> {
    let mut out = Vec::new();
    for b in &status.blocks {
        let pieces = b.nodes.len();
        let Some(p) = placement.blocks.iter().find(|p| p.block == b.name) else {
            out.push(t_args(
                "azctl-placement-unknown-block",
                &[("block", Arg::from(&b.name))],
            ));
            continue;
        };
        let mut per_dc: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for n in &b.nodes {
            let dc = p
                .slots
                .iter()
                .find(|x| x.node.as_deref() == Some(n.name.as_str()))
                .and_then(|x| x.datacenter.as_deref())
                .map(str::trim);
            match dc {
                Some(dc) if !dc.is_empty() => *per_dc.entry(dc).or_insert(0) += 1,
                _ => out.push(t_args(
                    "azctl-placement-unknown-node",
                    &[("block", Arg::from(&b.name)), ("node", Arg::from(&n.name))],
                )),
            }
        }
        let m = usize::try_from(b.m).unwrap_or(usize::MAX);
        for (dc, held) in per_dc {
            if held > m {
                out.push(t_args(
                    "azctl-placement-cannot-survive",
                    &[
                        ("block", Arg::from(&b.name)),
                        ("dc", Arg::from(dc)),
                        ("held", Arg::from(held)),
                        ("pieces", Arg::from(pieces)),
                        ("m", Arg::from(m)),
                    ],
                ));
            }
        }
    }
    out
}

// ==== parsing ====

/// The JSON object a command printed: the whole output, else its last line that is one (a
/// person's line before the document from an older azctl).
fn document_value(stdout: &str) -> Option<Value> {
    let whole = stdout.trim();
    if let Ok(v @ Value::Object(_)) = serde_json::from_str::<Value>(whole) {
        return Some(v);
    }
    whole
        .lines()
        .rev()
        .map(str::trim)
        .filter(|l| l.starts_with('{'))
        .find_map(|l| match serde_json::from_str::<Value>(l) {
            Ok(v @ Value::Object(_)) => Some(v),
            _ => None,
        })
}

/// An error document's `error`, if `v` is one.
fn failure_of(head: &Head, v: &Value) -> Option<Failure> {
    // a failure's `error` is an object with its kind; some documents carry their own `error`
    // field (null, or a string such as a plan's reason), and those stay documents
    let e = v.get("error").filter(|e| e.is_object())?;
    Some(Failure {
        head: head.clone(),
        kind: e
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or(azctl::api::kinds::FAILED)
            .to_string(),
        message: e
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        completed: e
            .get("completed")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default(),
        next: e.get("next").and_then(Value::as_str).map(String::from),
        peer: e
            .get("peer")
            .and_then(|p| serde_json::from_value(p.clone()).ok()),
        address: e.get("address").and_then(Value::as_str).map(String::from),
    })
}

/// `v` as `T`, or why not. A `null` reads as the field's default (as a missing field does):
/// the contract may print null where a newer azctl knows no value, and one null must not break
/// a whole page.
fn read<T: serde::de::DeserializeOwned>(mut v: Value) -> Result<T, String> {
    drop_nulls(&mut v);
    serde_json::from_value(v).map_err(|e| e.to_string())
}

/// Removes every `null` member of every object in `v` (array elements stay where they are).
fn drop_nulls(v: &mut Value) {
    match v {
        Value::Object(map) => {
            map.retain(|_, x| !x.is_null());
            for x in map.values_mut() {
                drop_nulls(x);
            }
        }
        Value::Array(items) => {
            for x in items.iter_mut() {
                drop_nulls(x);
            }
        }
        _ => {}
    }
}

/// The body of a document of `command`.
fn body_of(command: &str, v: Value) -> Result<Body, String> {
    // an action's plan or result names its action; `audit` has an `action` of its own (the
    // filter, null without one)
    if command != "audit" && v.get("action").is_some_and(Value::is_string) {
        return read(v).map(Body::Action);
    }
    Ok(match command {
        "status" => Body::Status(read(v)?),
        "connections" => Body::Connections(read(v)?),
        "capacity" => Body::Capacity(read(v)?),
        "logs" => Body::Logs(read(v)?),
        "trace" => Body::Trace(read(v)?),
        "disks" => Body::Disks(read(v)?),
        "disk status" => Body::DiskStatus(read(v)?),
        "net" => Body::Net(read(v)?),
        "speed" => Body::Speed(read(v)?),
        "selftest" => Body::SelfTest(read(v)?),
        "reports" | "reports all" => Body::Reports(read(v)?),
        "reports show" => Body::ReportShow(read(v)?),
        "incident list" => Body::IncidentList(read(v)?),
        "incident drive" => Body::IncidentDrive(read(v)?),
        "link list" => Body::LinkList(read(v)?),
        "payments list" => Body::Payments(read(v)?),
        "payments show" => Body::PaymentShow(read(v)?),
        "payments cash show" => Body::CashShow(read(v)?),
        "authority list" => Body::Authority(read(v)?),
        "authority show" => Body::AuthorityShow(read(v)?),
        "rollout status" => Body::RolloutStatus(read(v)?),
        "image list" => Body::Images(read(v)?),
        "alerts silence list" => Body::Silences(read(v)?),
        "profile list" => Body::Profiles(read(v)?),
        "release key status" => Body::ReleaseKey(read(v)?),
        "approvers list" => Body::Approvers(read(v)?),
        "locate object" | "locate chunk" => Body::Locate(read(v)?),
        "locate disk" => Body::LocateDisk(read(v)?),
        "secrets status" => Body::SecretsStatus(read(v)?),
        "secrets list" => Body::SecretsList(read(v)?),
        "providers status" => Body::Providers(read(v)?),
        "config show" => Body::Config(read(v)?),
        "dev status" => Body::DevStatus(read(v)?),
        "dev stack status" => Body::StackStatus(read(v)?),
        "dev settings" => Body::LocalReport(read(v)?),
        "dev keys" => Body::DevKeys(read(v)?),
        "dev logs" => Body::DevLogs(read(v)?),
        "dev rebalance" | "map moves" => Body::Rebalance(read(v)?),
        "audit" => Body::Audit(read(v)?),
        "drives bans" => Body::Bans(read(v)?),
        "payments cash list" => Body::CashList(read(v)?),
        "voucher list" => Body::Vouchers(read(v)?),
        "cert status" => Body::CertStatus(read(v)?),
        "dns failover status" => Body::Failover(read(v)?),
        "node-config" => Body::NodeConfig(read(v)?),
        "bucket list" => Body::Buckets(read(v)?),
        "node logs" => Body::NodeLogs(read(v)?),
        "block placement" => Body::Placement(read(v)?),
        "dns check" => Body::DnsCheck(read(v)?),
        "firewall status" => Body::Firewall(read(v)?),
        "vswitch status" => Body::Vswitch(read(v)?),
        "dns stale" => Body::DnsStale(read(v)?),
        "alerts list" => Body::Alerts(read(v)?),
        c if crate::finance::handles(c) => {
            Body::Finance(Box::new(crate::finance::read_body(c, v)?))
        }
        c if crate::prices::handles(c) => Body::Prices(Box::new(crate::prices::read_body(c, v)?)),
        c if crate::servers::handles(c) => {
            Body::Servers(Box::new(crate::servers::read_body(c, v)?))
        }
        c if crate::health::handles(c) => Body::Health(Box::new(crate::health::read_body(c, v)?)),
        c if crate::setup::calls::handles(c) => Body::Setup(Box::new(crate::setup::calls::read_body(c, v)?)),
        c if crate::mapedit::handles(c) => {
            Body::MapEditor(Box::new(crate::mapedit::read_body(c, v)?))
        }
        _ => Body::Other(v),
    })
}

/// A command's stdout and exit code (`None`: killed) as what it printed.
#[must_use]
pub fn parse(stdout: &str, exit: Option<i32>) -> Parsed {
    let Some(mut v) = document_value(stdout) else {
        let shown: String = stdout.trim().chars().take(300).collect();
        return Parsed::Bad(if shown.is_empty() {
            "azctl printed nothing".to_string()
        } else {
            format!("azctl printed no document: {shown}")
        });
    };
    // the window shows azctl's words, never the commands it quotes for a terminal
    strip_document(&mut v);
    let head: Head = match read(v.clone()) {
        Ok(h) => h,
        Err(e) => return Parsed::Bad(format!("no envelope: {e}")),
    };
    if head.contract != CONTRACT {
        return Parsed::Bad(format!(
            "contract {} (AzCtl reads contract {CONTRACT}): update AzCtl or azctl",
            head.contract
        ));
    }
    if let Some(f) = failure_of(&head, &v) {
        return Parsed::Error(f);
    }
    let command = head.command.clone().unwrap_or_default();
    match body_of(&command, v) {
        Ok(body) => Parsed::Doc(Document {
            head,
            body,
            findings: exit != Some(0),
        }),
        Err(why) => Parsed::Bad(format!("{command}: {why}")),
    }
}

/// `d` as the window shows it: through the same command stripping a document's JSON gets
/// ([`strip_commands`]), so a typed answer and a document read the same.
fn shown<T: serde::Serialize + serde::de::DeserializeOwned>(d: T) -> T {
    let Ok(mut v) = serde_json::to_value(&d) else {
        return d;
    };
    strip_commands(&mut v);
    serde_json::from_value(v).unwrap_or(d)
}

/// A typed call's answer (`runner::Answer`, the library's own structs) as the document its JSON
/// would be: the struct in an envelope of this call (`command`, the environment it ran on, now);
/// its error as an error document's failure, without the commands it quotes.
#[must_use]
pub fn of_answer(
    answer: Result<crate::runner::Answer, azctl::api::Failure>,
    env: Option<&str>,
    command: &str,
) -> Parsed {
    use crate::runner::Answer;
    let head = Head {
        contract: CONTRACT,
        command: Some(command.to_string()),
        env: env.map(str::to_string),
        at: crate::format::now(),
    };
    match answer {
        Ok(a) => Parsed::Doc(Document {
            head,
            body: match a {
                Answer::Status(d) => Body::Status(shown(d)),
                Answer::Images(d) => Body::Images(shown(d)),
                Answer::Silences(d) => Body::Silences(shown(d)),
                Answer::Action(a) => Body::Action(action_of(a)),
                Answer::DiskAdded(d) => Body::Action(done_of(
                    command,
                    d.summary(),
                    serde_json::to_value(&d).unwrap_or(Value::Null),
                )),
                Answer::NodeAdded(n) => Body::Action(done_of(
                    command,
                    n.summary(),
                    serde_json::to_value(&n).unwrap_or(Value::Null),
                )),
                Answer::Rebalance(d) => Body::Rebalance(d),
                Answer::MapEditor(d) => Body::MapEditor(Box::new(crate::mapedit::MapBody::Editor(*d))),
                Answer::MapPreview(p) => Body::MapEditor(Box::new(crate::mapedit::MapBody::Preview(*p))),
                Answer::MapKey(k) => Body::MapEditor(Box::new(crate::mapedit::MapBody::Key(k))),
                Answer::LocalReport(r) => Body::LocalReport(r),
                Answer::GoLive(r) => match *r {
                    crate::golive::Reply::Action(a) => Body::Action(action_of(a)),
                    other => Body::GoLive(Box::new(other)),
                },
                Answer::Setup(b) => Body::Setup(b),
                // the private key is the recovery step's alone (`crate::recovery`)
                Answer::SecretsInit(d) => Body::Action(done_of(
                    command,
                    crate::l10n::t_args(
                        "azctl-secrets-init-summary",
                        &[
                            ("repo", crate::l10n::Arg::from(d.repo.as_str())),
                            ("recipient", crate::l10n::Arg::from(d.public_key.as_str())),
                        ],
                    ),
                    serde_json::json!({ "public_key": d.public_key, "repo": d.repo }),
                )),
            },
            findings: false,
        }),
        Err(f) => Parsed::Error(Failure {
            head,
            kind: f.kind,
            message: without_commands(&f.message),
            completed: f.completed.iter().map(|c| without_commands(c)).collect(),
            next: f.next,
            peer: f.peer,
            address: f.address.map(String::from),
        }),
    }
}

/// The library's action document as the page reads one, without the commands its words quote.
#[must_use]
pub fn action_of(a: azctl::api::Action) -> ActionDoc {
    // asked before `a.action` moves out: the library's `is_destructive` borrows the whole action
    let destructive = a.is_destructive();
    ActionDoc {
        action: a.action,
        dry_run: a.dry_run,
        summary: without_commands(&a.summary),
        steps: a.steps.iter().map(|s| without_commands(s)).collect(),
        warnings: a.warnings.iter().map(|w| without_commands(w)).collect(),
        costs_money: a.costs_money,
        destructive,
        done: a.done,
        details: a.details,
        result: a.result,
    }
}

/// The action document of a change the library answered with what it did (`summary`, `result`):
/// done, nothing planned.
fn done_of(command: &str, summary: String, result: Value) -> ActionDoc {
    ActionDoc {
        action: command.to_string(),
        summary: without_commands(&summary),
        done: true,
        result,
        ..ActionDoc::default()
    }
}

/// A `logs --follow` event line: the event's fields, its time as `event_at`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct EventLine {
    id: Option<i64>,
    event_at: i64,
    node: String,
    level: String,
    kind: String,
    message: String,
    count: i64,
    source: String,
}

/// One line of `logs --follow` (`None`: a blank line or no line of the contract).
#[must_use]
pub fn parse_line(line: &str) -> Option<FollowLine> {
    let line = line.trim();
    if !line.starts_with('{') {
        return None;
    }
    let mut v: Value = serde_json::from_str(line).ok()?;
    strip_document(&mut v);
    let head: Head = read(v.clone()).ok()?;
    if head.contract != CONTRACT {
        return None;
    }
    if let Some(f) = failure_of(&head, &v) {
        return Some(FollowLine::Error(f));
    }
    match v.get("type").and_then(Value::as_str) {
        Some("rollup") => read(v).ok().map(FollowLine::Rollup),
        Some("event") => {
            let e: EventLine = read(v).ok()?;
            Some(FollowLine::Event(LogEvent {
                id: e.id,
                at: e.event_at,
                node: e.node,
                level: e.level,
                kind: e.kind,
                message: e.message,
                count: e.count,
                source: e.source,
            }))
        }
        _ => None,
    }
}

// ==== images (release images in Turso, signed in AzCtl) ====

// `image list` is the library's own struct (azctl::api), the same the CLI prints as JSON.
pub use azctl::api::{ImageRow, ImagesDoc, PreparedImage};

/// A hardware profile: the slug, what it is built for, which servers run it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ProfileRow {
    pub slug: String,
    pub arch: String,
    pub cpu_level: String,
    pub drivers: Vec<String>,
    pub servers: Vec<String>,
    /// Drafted from a specification, not captured on the machine yet.
    pub draft: bool,
    pub confirmed_at: Option<i64>,
    pub retired_at: Option<i64>,
}

/// `profile list`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ProfilesDoc {
    pub profiles: Vec<ProfileRow>,
}

/// A release key as the status names it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct KeyRow {
    pub id: String,
    pub in_keychain: bool,
    pub made_at: Option<i64>,
}

/// Which of the current key's shares exist (A on the phone, B a sealed file, C on paper).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct KeyShares {
    pub a: bool,
    pub b: bool,
    pub c: bool,
}

/// `release key status`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ReleaseKeyDoc {
    pub current: Option<KeyRow>,
    pub next: Option<KeyRow>,
    pub shares: KeyShares,
    /// `dev-passphrase` until the Developer ID, `touch-id` after.
    pub phase: String,
}

/// One approver (a paired phone, a key).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ApproverRow {
    pub id: String,
    pub name: String,
    pub kind: String,
}

/// `approvers list`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ApproversDoc {
    pub seq: i64,
    pub min: i64,
    pub members: Vec<ApproverRow>,
}

/// The map's rule, as `locate` states it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LocateRule {
    pub name: String,
    pub max_per_dc: u8,
    pub max_per_server: u8,
}

/// One shard position: where the map puts it and what the node found there.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LocateShard {
    pub pos: u8,
    pub disk: u32,
    pub disk_tag: String,
    pub server: u32,
    pub server_name: String,
    pub dc: u32,
    pub dc_name: String,
    /// `ok`, `substitute`, `missing`, `unreachable`, `unknown`.
    pub state: String,
    pub at: Option<u32>,
    pub len: Option<u32>,
}

/// How far a chunk is spread: distinct disks, servers, datacenters; the most on any one.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LocateSpread {
    pub disks: u8,
    pub servers: u8,
    pub datacenters: u8,
    pub max_per_disk: u8,
    pub max_per_server: u8,
    pub max_per_dc: u8,
    pub rule_kept: bool,
}

/// One chunk as `locate` reports it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LocateChunk {
    pub chunk: String,
    pub pg: u32,
    pub len: Option<u32>,
    pub shards: Vec<LocateShard>,
    pub spread: LocateSpread,
    pub relax: u8,
    pub whole: bool,
    pub readable: bool,
    pub asked: Option<String>,
    pub errors: Vec<String>,
}

/// The whole object in numbers.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LocateSummary {
    pub chunks: u64,
    pub whole: u64,
    pub readable: u64,
    pub rule_kept: u64,
    pub disks: u64,
    pub servers: u64,
    pub datacenters: u64,
}

/// The off-site copy's answer.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LocateOffsite {
    pub node: String,
    pub target: Option<String>,
    pub version: Option<u64>,
    pub present: Option<bool>,
    pub detail: String,
}

/// `locate object` (every chunk) and `locate chunk` (one, in `chunk`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LocateDoc {
    pub cluster: String,
    pub epoch: u64,
    pub rule: LocateRule,
    pub bucket: String,
    pub key: String,
    pub version: u64,
    pub size: u64,
    pub deleted_at: Option<i64>,
    pub node: String,
    pub chunks: Vec<LocateChunk>,
    pub chunk: Option<LocateChunk>,
    pub offsite: Option<LocateOffsite>,
    pub summary: Option<LocateSummary>,
    pub errors: Vec<String>,
}

impl LocateDoc {
    /// The chunks reported: the object's, or the one chunk.
    #[must_use]
    pub fn chunks(&self) -> Vec<&LocateChunk> {
        match &self.chunk {
            Some(c) => vec![c],
            None => self.chunks.iter().collect(),
        }
    }
}

/// One live shard on a disk.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LocateDiskShard {
    pub pg: u32,
    pub chunk: String,
    pub pos: u8,
    pub len: u64,
    pub epoch: u64,
}

/// `locate disk`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LocateDiskDoc {
    pub cluster: String,
    pub epoch: u64,
    pub node: String,
    pub disk: u32,
    pub disk_tag: String,
    pub total_shards: u64,
    pub groups: u64,
    pub shown: u64,
    pub more: bool,
    pub next_pg: Option<u32>,
    pub entries: Vec<LocateDiskShard>,
    pub errors: Vec<String>,
}

// ==== azctl's prose without its commands ====
//
// azctl writes its prose for a person at a terminal and quotes the commands to type there
// ("reset it (`azctl node reset`)", "no secrets repo: `azctl secrets init --local`"). AzCtl
// shows the same prose without them: every action is a button or a form on its page. Every
// document is read through [`strip_commands`] (`parse`, `parse_line`), so no page has to.

/// Words that only introduce a command ("run `azctl x`", "or `azctl y`"): they go with it.
const LEADS: [&str; 15] = [
    "run", "use", "try", "see", "with", "via", "then", "or", "and", "by", "using", "e.g.", "i.e.",
    "first", "again",
];

/// Words before a command inside a clause that only say how to do it ("reset it with
/// `azctl node reset` if it hangs"): they go with the command, the clause stays.
const HOW: [&str; 7] = ["with", "run", "using", "via", "by", "see", "use"];

/// What stands at the edge of the clause around a quoted command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    /// The start or the end of the text.
    Text,
    /// `(` before, `)` after.
    Paren,
    /// `;`.
    Semi,
    /// `: `.
    Colon,
    /// `, `.
    Comma,
    /// `. ` (a sentence's end).
    Stop,
    /// A line break.
    Line,
}

/// The backtick pairs of `s`, as (open, close) byte offsets; an unpaired last backtick is text.
fn quoted_spans(s: &str) -> Vec<(usize, usize)> {
    let ticks: Vec<usize> = s.match_indices('`').map(|(i, _)| i).collect();
    ticks.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect()
}

/// The clause's left edge before byte `from` (quoted spans skipped): its kind, where its
/// separator starts and where the clause starts.
fn left_edge(s: &str, spans: &[(usize, usize)], from: usize) -> (Edge, usize, usize) {
    let b = s.as_bytes();
    let followed_by_space = |i: usize| b.get(i + 1).is_none_or(|c| *c == b' ');
    let mut i = from;
    while i > 0 {
        i -= 1;
        if let Some((open, _)) = spans.iter().find(|(_, close)| *close == i) {
            i = *open;
            continue;
        }
        let edge = match b[i] {
            b'(' => Some(Edge::Paren),
            b';' => Some(Edge::Semi),
            b':' if followed_by_space(i) => Some(Edge::Colon),
            b',' if followed_by_space(i) => Some(Edge::Comma),
            b'.' if followed_by_space(i) => Some(Edge::Stop),
            b'\n' => Some(Edge::Line),
            _ => None,
        };
        if let Some(e) = edge {
            return (e, i, i + 1);
        }
    }
    (Edge::Text, 0, 0)
}

/// The clause's right edge from byte `from` on (quoted spans skipped): its kind and where the
/// clause ends (the edge's own byte, or the text's length).
fn right_edge(s: &str, spans: &[(usize, usize)], from: usize) -> (Edge, usize) {
    let b = s.as_bytes();
    let followed_by_space = |i: usize| b.get(i + 1).is_none_or(|c| matches!(*c, b' ' | b'\n'));
    let mut i = from;
    while i < b.len() {
        if let Some((_, close)) = spans.iter().find(|(open, _)| *open == i) {
            i = close + 1;
            continue;
        }
        let edge = match b[i] {
            b')' => Some(Edge::Paren),
            b';' => Some(Edge::Semi),
            b':' if followed_by_space(i) => Some(Edge::Colon),
            b',' if followed_by_space(i) => Some(Edge::Comma),
            b'.' if followed_by_space(i) => Some(Edge::Stop),
            b'\n' => Some(Edge::Line),
            _ => None,
        };
        if let Some(e) = edge {
            return (e, i);
        }
        i += 1;
    }
    (Edge::Text, b.len())
}

/// Byte `at` past the spaces that follow it.
fn past_spaces(s: &str, mut at: usize) -> usize {
    while s.as_bytes().get(at) == Some(&b' ') {
        at += 1;
    }
    at
}

/// The name of a command, for a sentence that cannot lose it: its subcommand words without
/// `azctl`, the switches and the values (`azctl prices schedule --from 2` is "prices schedule").
fn command_name(quoted: &str) -> String {
    quoted
        .split_whitespace()
        .skip(1)
        .take_while(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_lowercase() || c == '-') && !w.starts_with('-'))
        .collect::<Vec<_>>()
        .join(" ")
}

/// azctl's commands, as they follow its name on a command line: `azctl <one of these>` is a
/// command to type, `azctl prepares ...` is a sentence about azctl.
pub const AZCTL_COMMANDS: [&str; 40] = [
    "alert", "alerts", "authority", "backup", "block", "build", "cert", "check", "config", "dev",
    "disk", "dns", "drives", "finance", "firewall", "image", "init", "logs", "map", "net", "node",
    "offsite", "overflow", "payments", "prices", "providers", "release", "repair", "reports",
    "rollout", "schema", "scrub", "secrets", "selftest", "server", "speed", "status", "test",
    "trial", "vswitch",
];

/// Whether `text` at byte `at` names an azctl command (`azctl ` and one of [`AZCTL_COMMANDS`])
/// as a word of its own.
fn command_at(text: &str, at: usize) -> bool {
    let at_word = at == 0 || matches!(text.as_bytes()[at - 1], b' ' | b'(' | b'"' | b'\n');
    let next = text[at..].strip_prefix("azctl ").and_then(|rest| rest.split_whitespace().next());
    at_word && next.is_some_and(|w| AZCTL_COMMANDS.contains(&w))
}

/// The first unquoted `azctl <command> ...` of `s` (outside the quoted spans), as the byte
/// range of the command: from `azctl` to the clause's end or a bracket that opens after it.
fn unquoted_command(s: &str, spans: &[(usize, usize)]) -> Option<(usize, usize)> {
    let b = s.as_bytes();
    let mut from = 0;
    while let Some(at) = s[from..].find("azctl ").map(|i| i + from) {
        let quoted = spans.iter().any(|(open, close)| *open < at && at < *close);
        if !quoted && command_at(s, at) {
            let followed_by_space = |i: usize| b.get(i + 1).is_none_or(|c| matches!(*c, b' ' | b'\n'));
            let mut end = at + "azctl ".len();
            while end < b.len() {
                let stop = match b[end] {
                    b')' | b';' | b'\n' => true,
                    b',' | b'.' | b':' => followed_by_space(end),
                    b'(' => end > 0 && b[end - 1] == b' ',
                    _ => false,
                };
                if stop {
                    break;
                }
                end += 1;
            }
            let close = at + s[at..end].trim_end().len() - 1;
            return Some((at, close));
        }
        from = at + "azctl ".len();
    }
    None
}

/// `s` without the command at `open..=close` (`inner` is its text without the backticks), the
/// words around it kept as they read.
fn drop_command(s: &str, spans: &[(usize, usize)], open: usize, close: usize, inner: &str) -> String {
    let (left, sep, clause_start) = left_edge(s, spans, open);
    let (right, clause_end) = right_edge(s, spans, close + 1);
    let prefix = s[clause_start..open].trim();
    let lead_only = prefix
        .split_whitespace()
        .all(|w| LEADS.contains(&w.to_ascii_lowercase().as_str()));
    let cut = |from: usize, to: usize| join(&s[..from], &s[to..]);
    if lead_only {
        // the clause is about the command: it goes, with one of its separators
        return match (left, right) {
            (Edge::Semi | Edge::Colon | Edge::Comma, _) => cut(sep, clause_end),
            (Edge::Paren, Edge::Paren) => {
                let from = if sep > 0 && s.as_bytes()[sep - 1] == b' ' { sep - 1 } else { sep };
                cut(from, clause_end + 1)
            }
            _ => {
                let from = past_spaces(s, clause_start);
                let to = match right {
                    Edge::Semi | Edge::Comma | Edge::Colon | Edge::Stop => past_spaces(s, clause_end + 1),
                    Edge::Paren | Edge::Line | Edge::Text => clause_end,
                };
                cut(from, to)
            }
        };
    }
    // a word that only said how ("with", "run") goes with the command
    let before = s[..open].trim_end();
    if let Some(word_start) = before.rfind(' ').map(|i| i + 1) {
        if HOW.contains(&before[word_start..].to_ascii_lowercase().as_str()) {
            return cut(word_start, past_spaces(s, close + 1));
        }
    }
    // the sentence cannot lose it: its name, never a command to type
    format!("{}{}{}", &s[..open], command_name(inner), &s[close + 1..])
}

/// `left` and `right` where a command was cut out between them, the seam tidied: a bracket
/// left empty goes, no space before the punctuation that follows, one space where two met, and a
/// separator before the sentence's end gives way to it. Only the seam: text elsewhere keeps its
/// spacing (boot instructions are laid out with it).
fn join(left: &str, right: &str) -> String {
    let mut l = left.to_string();
    let mut r = right;
    if l.ends_with('(') && r.starts_with(')') {
        l.pop();
        r = &r[1..];
        if l.ends_with(' ') {
            l.pop();
        }
    }
    if r.starts_with([',', ';', '.', ':', ')']) {
        while l.ends_with(' ') {
            l.pop();
        }
    }
    if l.ends_with(' ') {
        r = r.trim_start_matches(' ');
    }
    if l.ends_with([',', ';', ':']) && r.starts_with(['.', ')', ',', ';']) {
        l.pop();
    }
    format!("{l}{r}")
}

/// The text once its commands are out: no separator or space left at its ends, and no line
/// left with nothing but its list number ("4." of a step that was only commands).
fn finish(s: &str) -> String {
    let lines: Vec<&str> = s
        .split('\n')
        .filter(|line| {
            let t = line.trim();
            let marker = t.strip_suffix('.').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            !(marker || t == "-" || t == "*" || t == "\u{2022}")
        })
        .collect();
    lines
        .join("\n")
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':'))
        .to_string()
}

/// `text` without the azctl commands it quotes (backticks around `azctl ...`): a clause about
/// the command goes with it, a bracket around it too, a word that only introduced it as well; a
/// sentence that cannot lose it names it without `azctl`. Other quoted words stay. Text that
/// quotes no command comes back as it was.
#[must_use]
pub fn without_commands(text: &str) -> String {
    let mut s = text.to_string();
    let mut changed = false;
    loop {
        let spans = quoted_spans(&s);
        let found = spans.iter().copied().find(|(open, close)| {
            let inner = &s[open + 1..*close];
            inner == "azctl" || inner.starts_with("azctl ")
        });
        let Some((open, close)) = found else { break };
        changed = true;
        s = if &s[open + 1..close] == "azctl" {
            // the name alone is no command: it loses its backticks
            format!("{}azctl{}", &s[..open], &s[close + 1..])
        } else {
            let inner = s[open + 1..close].to_string();
            drop_command(&s, &spans, open, close, &inner)
        };
    }
    // azctl does not always quote its commands: a text that is nothing but one goes whole (a
    // disk's advice "azctl disk weight 4 500"), one inside a sentence goes as a quoted one does
    if command_at(s.trim_start(), 0) {
        return String::new();
    }
    loop {
        let spans = quoted_spans(&s);
        let Some((open, close)) = unquoted_command(&s, &spans) else { break };
        changed = true;
        let inner = s[open..=close].to_string();
        s = drop_command(&s, &spans, open, close, &inner);
    }
    if changed {
        finish(&s)
    } else {
        s
    }
}

/// What finishes a run that stopped halfway (the error's `next`), as words a person acts on:
/// azctl names the command to run (`azctl status b1`), which AzCtl shows nowhere; `None` when the
/// command was all.
#[must_use]
pub fn next_words(next: &str) -> Option<String> {
    let kept: Vec<&str> = next
        .split("; ")
        .map(str::trim)
        .filter(|c| !c.is_empty() && !c.starts_with("azctl ") && *c != "azctl")
        .collect();
    let words = without_commands(&kept.join("; "));
    (!words.is_empty()).then_some(words)
}

/// [`strip_commands`] over a whole document, except its error's `next`: that field is the command
/// that finishes a run that stopped halfway, kept as it is (as a typed call's failure keeps it)
/// and turned into words where the window shows it ([`next_words`]). Stripped here, a `next`
/// that is nothing but a command became an empty string.
fn strip_document(v: &mut Value) {
    let next = v.pointer_mut("/error/next").map(Value::take);
    strip_commands(v);
    if let (Some(next), Some(slot)) = (next, v.pointer_mut("/error/next")) {
        *slot = next;
    }
}

/// Every string of `v` through [`without_commands`] (only those that quote a command change);
/// an element of a list that was nothing but commands (a plan's step "`azctl map plan` shows
/// the moves; `azctl map apply` publishes them") leaves the list.
pub fn strip_commands(v: &mut Value) {
    match v {
        Value::String(s) if s.contains("azctl") => *s = without_commands(s),
        Value::Array(items) => {
            items.retain_mut(|x| {
                let quoted = matches!(x, Value::String(s) if s.contains("azctl"));
                strip_commands(x);
                !(quoted && matches!(x, Value::String(s) if s.is_empty()))
            });
        }
        Value::Object(map) => map.values_mut().for_each(strip_commands),
        _ => {}
    }
}

#[cfg(test)]
#[path = "tests/model_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/coverage_tests.rs"]
mod coverage_tests;
