//! `azctl` (the `ctl` role, D14): every operator workflow. `azctl <command>` and `azctl ctl <command>` are
//! the same; `azctl init` (when not PID 1) is the interactive first-time setup. `azctl --json <command>`
//! is the machine mode the AzCtl GUI drives (iso/docs/AZCTL-JSON.md, [`out`]).

/// A line for the person at the terminal ([`out::say_line`]): stdout, or stderr under `--json`
/// (stdout then carries only the command's JSON document).
macro_rules! say {
    () => {
        $crate::ctl::out::say_line("")
    };
    ($($arg:tt)*) => {
        $crate::ctl::out::say_line(&format!($($arg)*))
    };
}

pub mod abroad;
pub mod account_invite;
pub mod account_order;
pub mod account_set;
pub mod acme;
pub mod alerts;
pub mod api;
pub mod api_golive;
pub mod approvers;
pub mod archive;
pub mod audit;
pub mod authority;
pub mod backup;
pub mod backup_host;
pub mod bookkeeping;
pub mod box_keys;
pub mod build;
pub mod canary;
pub mod case;
pub mod cash;
pub mod cert;
pub mod cert_setup;
pub mod command_spec;
pub mod config;
pub mod connections;
pub mod control;
pub mod daily;
pub mod dbcheck;
pub mod dbmove;
pub mod dbsetup;
pub mod dev;
pub mod devenv;
pub mod devsim;
// the local stack's Workers under wrangler dev (the go-live deploys are `workers`)
pub mod devworkers;
pub mod disklife;
pub mod drill;
pub mod drives;
pub mod env;
pub mod eric;
pub mod failover;
pub mod fatimg;
// a lock between processes on one computer (single flight of the admin-token rotation)
pub mod file_lock;
pub mod finance;
pub mod firewall;
pub mod first_address;
pub mod fleet;
pub mod git;
pub mod github;
pub mod golive;
pub mod health;
pub mod http;
pub mod image;
pub mod incident;
pub mod inputs;
pub mod iso;
pub mod keychain;
pub mod kit;
pub mod localrun;
pub mod locate;
pub mod look;
pub mod map;
pub mod mapedit;
pub mod meta;
pub mod net;
pub mod netops;
pub mod node_admin;
pub mod node_logs;
pub mod offsite;
pub mod ops;
// one destructive run at a time, and the proof that it is still the one (the lease of a long command)
pub mod operation;
pub mod operator_card;
pub mod out;
pub mod overflow;
pub mod pay_deliver;
pub mod pay_preflight;
pub mod payments;
pub mod payments_key;
pub mod paysetup;
pub mod prices;
pub mod prices_charts;
pub mod profiles;
// starts a process-mode node again as the release it ended for (`azctl node-keeper`)
#[cfg_attr(
    not(feature = "local"),
    allow(
        dead_code,
        reason = "only a build with `local` has the role; dev.rs uses the names"
    )
)]
pub mod keeper;
// the local environment's processes by pid: system calls, no kill, ps or sysctl
pub mod procs;
pub mod providers;
pub mod qr;
pub mod rebalance;
pub mod release;
pub mod relkey;
pub mod relvault;
pub mod rescue;
pub mod running;
pub mod schema;
pub mod sealed_to;
pub mod secrets;
pub mod seen;
pub(crate) mod server_orders;
pub mod servers;
pub mod settlement;
pub mod setup;
pub mod signed;
pub mod signed_lists;
pub mod sites;
pub mod speed;
// the whole local stack from one call (`dev stack`, the GUI's Local stack card)
pub mod stack;
// the local environment's state folder, found or reported missing, and removed only through a proof
pub mod statedir;
pub mod strangers;
// what a destructive command acts on, in words a person reads (the action document's `targets`)
pub mod target;
// the test suites `azctl test ...` runs: a panic there is a failed check of the dev harness
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
pub mod testing;
pub mod tools;
pub mod trial;
pub mod turso;
// whether two addresses of a bucket lead to two clusters, asked of the servers before a copy is deleted
pub mod two_places;
pub mod verify;
pub mod vm;
pub mod voucher;
pub mod words;
// the cloud services deployed through Cloudflare's API (go-live); the local stack's are `devworkers`
pub mod workers;

#[cfg(test)]
mod arch30_3_tests;
#[cfg(test)]
mod disklife_tests;
#[cfg(test)]
mod image_schema_tests;
#[cfg(test)]
mod json_tests;
#[cfg(test)]
mod keyrot_tests;
// the lease a command's row names is taken by its admission, on a watched stand-in database
#[cfg(test)]
mod lease_tests;
#[cfg(test)]
mod map_tests;
#[cfg(test)]
mod prices_tests;
#[cfg(test)]
mod provider_names_tests;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod rotate_tests;
#[cfg(test)]
mod secret_sinks_tests;
// what a real sqld does with the tokens azctl mints (AZLIN_SQLD; ARCH31-4a, X-DELTA-ARCH31-1)
#[cfg(test)]
mod sqld_proof_tests;
// the typed control-database reads of azlin-proto's `q` on a real SQLite: azctl's statement registry, the shapes a
// column is stored in, the work of a statement in VM steps (ARCH31-5)
#[cfg(test)]
mod q_kit_tests;
// a stand-in database that fails a request on demand, for the money commands' cut tests
#[cfg(test)]
pub(crate) mod faulty_db_tests;

// a stand-in HTTP server for the API clients' tests (GitHub, Cloudflare)
#[cfg(test)]
pub(crate) mod stub_http;

// a writer a test reads a run's output back from
#[cfg(test)]
pub(crate) mod test_io;

#[cfg(test)]
mod provision_script_tests;
#[cfg(test)]
mod trial_tests;
#[cfg(test)]
mod units_tests;

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use serde_json::json;

use self::config::CtlConfig;
use self::control::Ctl;
use self::out::Action;

#[derive(Parser, Debug)]
#[command(
    name = "azctl",
    version,
    about = "Azlin Storage: the operator CLI",
    disable_help_subcommand = true
)]
pub struct Cli {
    /// Environment: trial | live (dev commands use their own `dev` environment).
    #[arg(long, global = true)]
    pub env: Option<String>,
    /// Answer yes to confirmations (scripted tests against a test account only).
    #[arg(long, global = true)]
    pub yes: bool,
    /// One JSON document on stdout instead of text (iso/docs/AZCTL-JSON.md); never asks, a question
    /// is an error unless --yes answers it.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Interactive first-time setup: Turso, keys, secrets repo; secrets go to the OS keychain.
    Init {
        /// Non-interactive: take AZLIN_TURSO_URL / AZLIN_TURSO_TOKEN from the environment.
        #[arg(long)]
        non_interactive: bool,
    },
    /// Show or change ctl's configuration (`config set secrets.repo <url|path>`).
    Config {
        #[command(subcommand)]
        cmd: ConfigCmd,
    },
    /// Apply `schema/control.sql` to the environment's database.
    Schema {
        #[command(subcommand)]
        cmd: SchemaCmd,
    },
    /// The control plane's databases (`ctl`, `ops`, `accounts`, `biz`): which token opens which.
    Db {
        #[command(subcommand)]
        cmd: DbCmd,
    },
    /// Blocks: create, list, rotate secrets.
    Block {
        #[command(subcommand)]
        cmd: BlockCmd,
    },
    /// Nodes: add (seed + node.toml), list.
    Node {
        #[command(subcommand)]
        cmd: NodeCmd,
    },
    /// Buckets: create, list, set flags, delete.
    Bucket {
        #[command(subcommand)]
        cmd: BucketCmd,
    },
    /// Long-lived S3 keys for third-party tools.
    Key {
        #[command(subcommand)]
        cmd: KeyCmd,
    },
    /// Temporary credentials for a bucket, minted by ctl (tests and curl).
    Creds {
        #[arg(long)]
        bucket: String,
        #[arg(long, default_value = "d_ctl")]
        drive: String,
        #[arg(long, default_value = "rw")]
        perms: String,
    },
    /// The local environment: `dev up --processes`, `dev down`, `dev status`, `dev logs`, `dev keys`,
    /// test drives, `dev use-local` for the apps on this computer.
    Dev {
        #[command(subcommand)]
        cmd: DevCmd,
    },
    /// The test suites: e2e, chaos, sim, kernel, gui, release, differential.
    Test {
        #[command(subcommand)]
        cmd: TestCmd,
    },
    /// Build artifacts (binaries, kernels, images) locally; `build fetch` fills the input cache.
    Build {
        #[command(subcommand)]
        cmd: Option<BuildCmd>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        host: bool,
        #[arg(long = "image-binaries")]
        image_binaries: bool,
        #[arg(long)]
        kernels: bool,
        #[arg(long)]
        images: bool,
        #[arg(long)]
        offline: bool,
        #[arg(long)]
        release: bool,
        /// The image lines to build (`generic-x86-v1`, `generic-arm64-v80`; default: both). Each
        /// carries every profile of its arch.
        #[arg(long)]
        image: Vec<String>,
    },
    /// Revoke a drive or a member at once (nodes poll revocations).
    Revoke {
        drive: String,
        #[arg(long)]
        member: Option<String>,
        /// Show what would be revoked; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Set a runtime knob nodes read on each poll (§7.7 rule 8), e.g. `delete_rate_per_10s 2000`;
    /// without arguments, list them (a sealed value shows only its size).
    NodeConfig {
        key: Option<String>,
        value: Option<String>,
    },
    /// Fleet overview: blocks, nodes, health, repair, capacity, releases (`status b1` for one block).
    Status { block: Option<String> },
    /// Events from Turso; `--node` adds the live ring; `--since 30d` reads the rollups (`--raw` the archives).
    Logs {
        #[arg(short, long)]
        follow: bool,
        #[arg(long)]
        node: Option<String>,
        #[arg(long)]
        level: Option<String>,
        #[arg(long, default_value = "24h")]
        since: String,
        #[arg(long)]
        raw: bool,
    },
    /// The daily report; `--discord` posts it to the webhook.
    Report {
        #[arg(long)]
        discord: bool,
    },
    /// SMART table for every disk, worst first.
    Disks,
    /// Sites (§7.14): where servers stand, which image they boot, placement preference, draining.
    Site {
        #[command(subcommand)]
        cmd: SiteCmd,
    },
    /// A node's disks at runtime (§7.14): status, evacuate one to pull it, rebalance, pick up a new one;
    /// and the disks of the cluster map: add, state, weight, replace.
    Disk {
        #[command(subcommand)]
        cmd: DiskCmd,
    },
    /// The accounts of the storage.
    Account {
        #[command(subcommand)]
        cmd: AccountCmd,
    },
    /// The cluster map: show, plan (the dry run), apply (sign and publish), progress, the rule,
    /// datacenters, the operator's map key.
    Map {
        #[command(subcommand)]
        cmd: MapCmd,
    },
    /// An entry of the metadata group that stops the servers: they pass it over, or try it again.
    Meta {
        #[command(subcommand)]
        cmd: meta::MetaCmd,
    },
    /// Servers of the cluster map: add a new one, its hardware report and check, confirm its
    /// disks, drain, remove, list.
    Server {
        #[command(subcommand)]
        cmd: ServerCmd,
    },
    /// Hardware profiles (iso/kernel/profiles): capture one from a real server, register the
    /// checked-in ones in the control database, list them with their servers.
    Profile {
        #[command(subcommand)]
        cmd: ProfileCmd,
    },
    /// Repair: `repair <block>` shows a block's progress; `repair now [--disk D|--pg P]`,
    /// `pause [--for 4h]`, `resume` and `status` drive the placement-group engine of every
    /// server of the map (status: backlog by priority, bytes left, ETA; backfill and home are the
    /// rebalancing after a map change).
    #[command(args_conflicts_with_subcommands = true)]
    Repair {
        block: Option<String>,
        #[command(subcommand)]
        cmd: Option<RepairCmd>,
    },
    /// "Is everything OK?": every server checks a sample of its chunks where they lie (all 6
    /// shards against their hashes, parity recomputed, the chunk's hash) and reports its
    /// placement groups; with each server's configuration check, SMART, the map epochs and the
    /// off-site copy, one green, amber or red verdict with its reasons. No data leaves the servers.
    Check {
        /// Placement groups each server samples (one chunk each).
        #[arg(long, default_value_t = 20)]
        sample: u32,
        /// Only this placement group.
        #[arg(long)]
        pg: Option<u32>,
        /// Every chunk of the sampled groups.
        #[arg(long)]
        deep: bool,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// Scrub a disk now: the light round again, or a deep run (every byte against its hashes).
    Scrub {
        #[command(subcommand)]
        cmd: ScrubCmd,
    },
    /// Fill per block vs the 40 / 50 / 85 % thresholds and the date to order the next block.
    Capacity,
    /// Who is connected: drives, members and devices in Turso, each node's open S3 connections, the
    /// load balancer's count.
    Connections,
    /// DNS (Turso, the Cloudflare zone, the system resolver), reverse DNS, and per node a ping, a TCP
    /// connect, /health and the admin port; every probe timed.
    Net {
        /// Only this node (no block names, no endpoints).
        #[arg(long)]
        node: Option<String>,
        #[arg(long)]
        no_ping: bool,
        #[arg(long)]
        no_dns: bool,
    },
    /// Upload and download throughput through each block's endpoint (and with --nodes each node).
    Speed {
        /// Bytes per object, e.g. 8MB.
        #[arg(long, default_value = "8MB")]
        size: String,
        #[arg(long, default_value_t = 3)]
        count: u32,
        #[arg(long)]
        block: Option<String>,
        /// The bucket (default: the dev test bucket, else azlin-selftest-<block>).
        #[arg(long)]
        bucket: Option<String>,
        #[arg(long)]
        nodes: bool,
    },
    /// A test object end to end: put, head, get and blake3, list, delete, gone; every step timed.
    Selftest {
        #[arg(long, default_value = "1MB")]
        size: String,
        #[arg(long)]
        block: Option<String>,
        /// The bucket (default: the dev test bucket, else azlin-selftest-<block>).
        #[arg(long)]
        bucket: Option<String>,
        /// Also read the object through every node of the block.
        #[arg(long)]
        nodes: bool,
    },
    /// Content reports (DSA): list the open ones, decide one.
    Reports {
        #[command(subcommand)]
        cmd: Option<ReportsCmd>,
    },
    /// What was paid for, from the payments site to the storage.
    Pay {
        #[command(subcommand)]
        cmd: PayCmd,
    },
    /// Chargebacks, SEPA returns and refunds (§18.10): accept a loss, stop a mandate; never a drive.
    Payments {
        #[command(subcommand)]
        cmd: PaymentsCmd,
    },
    /// Whether this environment may take money: Stripe's key and its rights, the webhook address and its events, the
    /// publishable key, the tax setting; then the steps only the holder of the account can do.
    Golive {
        #[command(subcommand)]
        cmd: GoliveCmd,
    },
    /// Price ladders: the active one and every signed version, drafts, the plan, apply (signed
    /// with the operator's key, for new customers), a change for existing customers with its
    /// notice, the competitor table, the ladder function.
    Prices {
        #[command(subcommand)]
        cmd: PricesCmd,
    },
    /// Abuse (CONTRACT ban v1): ban a drive with a grace period, lift a ban, delete the objects
    /// behind a reported share link.
    Drives {
        #[command(subcommand)]
        cmd: DrivesCmd,
    },
    /// The cold archive of drives locked unpaid past their read-only time: the review list (every
    /// unpaid drive's timeline and the next step), a locked drive's files to an offline disk and
    /// back. Nothing here deletes a customer's data.
    Archive {
        #[command(subcommand)]
        cmd: ArchiveCmd,
    },
    /// Azlin's own VAT (iso/docs/PRICES.md): revenue, the UStVA, the OSS return, the DATEV
    /// export, the evidence, the rates, the deadlines, the costs, a projection.
    Finance {
        #[command(subcommand)]
        cmd: FinanceCmd,
    },
    /// Requests from police, prosecutors and courts (§18.10): record, see what we hold, respond.
    Authority {
        #[command(subcommand)]
        cmd: AuthorityCmd,
    },
    /// The operator's actions (`rollout_log`): every one of the window, newest first.
    Audit {
        #[arg(long, default_value = "30", value_parser = days_arg)]
        days: azlin_proto::units::Days,
        /// Only actions starting with this (`rollout`, `drives-`, `secrets-rotate`).
        #[arg(long)]
        action: Option<String>,
    },
    /// Find a request id (`<node>-<seq>`) in the node's events and live ring.
    Trace { request_id: String },
    /// Where data lies: an object's chunks, one chunk or a disk's shards - the disk, server and
    /// datacenter of every shard, what the nodes hold, the spread against the rule, the
    /// off-site copy. The proof, after a test upload, that the data landed apart and is backed up.
    Locate {
        #[command(subcommand)]
        cmd: locate::LocateCmd,
    },
    /// The watcher, natively: evaluate the alert rules once (or every --interval seconds) and send
    /// the due notices through this machine's channels.
    Watch {
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        interval: Option<u64>,
    },
    /// The watcher's alerts: the open ones with what to do, a test alert, mutes, silences, the
    /// rule table. `azctl alert ...` is the same command.
    #[command(alias = "alert")]
    Alerts {
        #[command(subcommand)]
        cmd: AlertsCmd,
    },
    /// The secrets repo (D26): age-encrypted YAML per environment, your identity in the keychain.
    Secrets {
        #[command(subcommand)]
        cmd: SecretsCmd,
    },
    /// The environment's providers: each a name you pick, a provider type (`providers types`)
    /// and that type's fields; secret fields go to the secrets repo. `providers status` lists
    /// their servers next to ours.
    Providers {
        #[command(subcommand)]
        cmd: ProvidersCmd,
    },
    /// The Cloudflare load balancer and DNS (`lb sync` makes Cloudflare match Turso).
    Lb {
        #[command(subcommand)]
        cmd: LbCmd,
    },
    /// DNS helpers (`dns rdns` sets reverse DNS for every node IP).
    Dns {
        #[command(subcommand)]
        cmd: DnsCmd,
    },
    /// The opt-in vSwitch between the block's servers: `vswitch set` (node.toml [vswitch] through
    /// each node's admin port, then the signed rows that move the cluster port onto it),
    /// `vswitch status`.
    Vswitch {
        #[command(subcommand)]
        cmd: VswitchCmd,
    },
    /// The providers' firewalls in front of the nodes (§7.1): 443 open, 7000 to the block, 9100 and 22 to
    /// the operator (`firewall sync --admin-from <cidr>`).
    Firewall {
        #[command(subcommand)]
        cmd: FirewallCmd,
    },
    /// The block certificate (D13): `cert issue` (Let's Encrypt, DNS-01 at Cloudflare), `renew`
    /// (when two thirds of its life are over), `status`, `import` (certbot's or another's).
    Cert {
        #[command(subcommand)]
        cmd: CertCmd,
    },
    /// Releases (§16.2): prepare (commit a tag's release decisions), allow-downgrade, the keys.
    Release {
        #[command(subcommand)]
        cmd: ReleaseCmd,
    },
    /// Release images: import from CI, reproduce, sign, upload, verify, activate, push, media,
    /// retire, gc (iso/docs/RELEASES.md).
    Image {
        #[command(subcommand)]
        cmd: ImageCmd,
    },
    /// Pair a phone in person (a QR code, then the same six digits on both screens); `pair list`,
    /// `pair forget <device id>`. Pairing gives no rights: `approvers add` does.
    Pair {
        #[command(subcommand)]
        cmd: Option<PairCmd>,
        /// The name the phone shows for this computer (kept for later pairings).
        #[arg(long)]
        name: Option<String>,
    },
    /// The phones that approve release images: the list in the control database, and changes to
    /// it (signed by two of: this computer's release key, the offline next key, a current
    /// approver on its phone).
    Approvers {
        #[command(subcommand)]
        cmd: Option<ApproversCmd>,
    },
    /// The card customers add this storage service with in AzDrive, azdrive and the Sync SDK: a signed text
    /// with the name, the address of the token server, the storage hosts and the key of the prices.
    OperatorCard {
        #[command(subcommand)]
        cmd: Option<OperatorCardCmd>,
    },
    /// Releases to nodes: `rollout start <version>` (canary first, one node per block), halt, resume, status.
    Rollout {
        #[command(subcommand)]
        cmd: RolloutCmd,
    },
    /// Every node (of one block) back to a published release at once (§7.7 rule 2).
    Rollback {
        version: String,
        #[arg(long)]
        block: Option<String>,
        #[arg(long)]
        dry_run: bool,
        /// The downgrade permission from `azctl release allow-downgrade` (needed when the
        /// version is below a node's floor).
        #[arg(long)]
        permission: Option<std::path::PathBuf>,
    },
    /// What happened to one drive: lockdowns, restores, members, revocations, events (§18.6, §18.7).
    Incident {
        #[command(subcommand)]
        cmd: IncidentCmd,
    },
    /// Public links: block or unblock one for every node (DSA notice and action, §7.8).
    Link {
        #[command(subcommand)]
        cmd: LinkCmd,
    },
    /// The overflow block on an external S3 (§7.10): `overflow up` creates it, `overflow drill` proves it.
    Overflow {
        #[command(subcommand)]
        cmd: OverflowCmd,
    },
    /// The storage canary: writes a few objects into its bucket each round and reads back what it
    /// and the round before wrote plus a sample of older ones; rounds go into `canary_runs`, which
    /// the watcher pages on (`canary-failed`) and watches for silence (`canary-stalled`).
    Canary {
        #[arg(long, default_value = "azlin-canary")]
        bucket: String,
        /// Objects per round (their sizes cycle from empty to past the 4 MiB chunk border).
        #[arg(long, default_value_t = 5)]
        objects: usize,
        /// Older objects read back per round.
        #[arg(long, default_value_t = 16)]
        sample: usize,
        /// Objects older than this are deleted.
        #[arg(long, default_value = "48h")]
        retention: String,
        /// Between rounds with --loop.
        #[arg(long, default_value = "10m")]
        interval: String,
        /// Round after round, for good.
        #[arg(long = "loop")]
        repeat: bool,
        /// The newest rounds from `canary_runs` instead of a round.
        #[arg(long)]
        report: bool,
    },
    /// The one-server stage's off-site copy: its state, an object's repair from it, a server's
    /// restore from it.
    Offsite {
        #[command(subcommand)]
        cmd: OffsiteCmd,
    },
    /// Our own encrypted export of Turso (the control plane): make it, drill it, restore it.
    Backup {
        #[command(subcommand)]
        cmd: BackupCmd,
    },
    /// The recovery kit: one sheet in the safe that brings the cluster back when every server and every computer is gone.
    Kit {
        #[command(subcommand)]
        cmd: kit::command::KitCmd,
    },
    /// Read every object of a bucket end to end and compare with recorded hashes (D49).
    Verify {
        #[arg(long)]
        bucket: String,
        /// `{"key": "<blake3 hex>"}` from the load generator or a test drive's metadata repo.
        #[arg(long)]
        records: Option<String>,
        /// Read rate cap (low priority), e.g. 20MB.
        #[arg(long, default_value = "20MB")]
        rate: String,
        #[arg(long)]
        limit: Option<u64>,
        /// Keep verifying, round after round.
        #[arg(long = "loop")]
        repeat: bool,
    },
    /// The trial's exit checklist (§7.13).
    Trial {
        #[command(subcommand)]
        cmd: TrialCmd,
    },
    /// Vouchers for cash by post (D57): codes into Turso, a PDF of QR codes to print.
    Voucher {
        #[command(subcommand)]
        cmd: VoucherCmd,
    },
    /// Mint an sqld / Turso-style JWT from the environment's signing seed (local sqld only).
    Jwt {
        #[arg(long, default_value = "rw")]
        access: String,
        #[arg(long, default_value = "30d")]
        expires: String,
        #[arg(long)]
        sub: Option<String>,
        /// Dev environment: take the seed from the dev state dir.
        #[arg(long)]
        dev: bool,
        /// Print the seed's public key instead, the PEM file sqld verifies with (`--auth-jwt-key-file`).
        #[arg(long)]
        public_pem: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum AlertsCmd {
    /// The open alerts with what to do, the mutes, and the resolved ones of the last days.
    List {
        #[arg(long, default_value_t = 7)]
        days: u32,
    },
    /// A test alert: the watcher sends it on its next run through every channel it has.
    Test {
        /// Also send it now from this machine, through the channels it knows.
        #[arg(long)]
        direct: bool,
    },
    /// Mute a class: its pages open and show in AzCtl, nobody is told until the mute ends.
    Mute {
        class: String,
        /// How long: 30m, 2h, 1d (at most 30 days).
        #[arg(long = "for", value_name = "DURATION", default_value = "2h")]
        duration: String,
        /// Only this node's pages.
        #[arg(long, conflicts_with = "block")]
        node: Option<i64>,
        /// Only this block's pages.
        #[arg(long)]
        block: Option<i64>,
    },
    /// Lift a mute; an open page of the class is told on the watcher's next run.
    Unmute {
        class: String,
        #[arg(long, conflicts_with = "block")]
        node: Option<i64>,
        #[arg(long)]
        block: Option<i64>,
    },
    /// Close an open page by hand, with an audit row: only a page of a class this AzCtl does not know (a newer
    /// watcher wrote it) or one a release retired; a page of a known class is closed by its rule.
    Resolve {
        /// The page's key, as `alerts list` shows it (`node-down:n7`).
        key: String,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Every alert class: its severity, when it opens, its notice and what to do.
    Rules,
    /// Silences: alerts matching labels open and show as silenced, but page nobody until the
    /// silence ends (at most 90 days).
    Silence {
        #[command(subcommand)]
        cmd: SilenceCmd,
    },
}

#[derive(Subcommand, Debug)]
pub enum SilenceCmd {
    /// A silence: `--match alert=offsite-missing [--match node=7] [--match site=ams1] --for 14d
    /// --reason "..."`. Every matcher must hold; labels: alert, node, block, site, severity.
    Add {
        /// `label=value`, repeated; all must hold.
        #[arg(long = "match", value_name = "LABEL=VALUE", required = true)]
        matchers: Vec<String>,
        /// How long: 2h, 14d (at most 90 days; a silence always ends).
        #[arg(long = "for", value_name = "DURATION")]
        duration: String,
        /// Why: shown next to the silenced alerts.
        #[arg(long)]
        reason: String,
        /// Who (default: AZLIN_OPERATOR, else the login name).
        #[arg(long)]
        author: Option<String>,
    },
    /// The silences in force.
    List,
    /// End a silence now: what it held back pages on the watcher's next run.
    Expire { id: i64 },
}

#[derive(Subcommand, Debug)]
pub enum SecretsCmd {
    /// Your identity (in the keychain; a new one's private key printed once, to keep) and
    /// the repo layout; `--local` without a remote.
    Init {
        #[arg(long)]
        local: bool,
        /// The plan: which identity and which repo, nothing made.
        #[arg(long)]
        dry_run: bool,
    },
    /// Decrypt a file into $EDITOR, re-encrypt on save; plaintext never stays on disk.
    Edit {
        file: String,
    },
    /// A value: `trial/cloudflare.token`.
    Get {
        path: String,
    },
    Set {
        path: String,
        /// The value, or `-` to read it from stdin (keeps it off the command line).
        value: String,
    },
    List,
    /// Install a Worker's secrets from the secrets repo: `push token-server` or `push watcher`.
    Push {
        what: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// A new value for what ctl mints itself: `token-master` (a new generation, §4.9), `node-admin
    /// <node>|--all` (through the node, §7.2), `box-keys` (the keys the control database's secrets
    /// are sealed to, changed once to P-384 with ML-KEM-1024), `identity` (this computer's key to
    /// the secrets repo, changed once the same way); provider keys rotate at the provider.
    Rotate {
        name: String,
        /// `node-admin`: the node.
        target: Option<String>,
        /// `node-admin`: every node.
        #[arg(long)]
        all: bool,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// The keychain's token-master generation as the nodes' trust anchor (node.toml `master_keys`,
    /// through each node's admin token); they drop their pinned trust (§4.9).
    Anchor {
        node: Option<String>,
        /// Every node.
        #[arg(long)]
        all: bool,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// A key that opens the secrets repo and the servers' daily exports of the control database:
    /// its public key joins the repo's recipients, every file is encrypted again, and
    /// the servers are told (node_config backup_recipients).
    AddRecipient {
        pubkey: String,
    },
    /// A key that no longer opens them: it leaves the repo's recipients and the servers' row. What
    /// it could read stays readable by it (the repo's history, the exports already made).
    RemoveRecipient {
        pubkey: String,
    },
    /// The computers that open the secrets repo, by fingerprint, and whether their list counts here.
    Recipients,
    /// Seal files for the list of the repo from now on: for a list that another computer of yours
    /// changed. Compare its fingerprint with the one that `azctl secrets recipients` shows there.
    AcceptRecipients {
        /// The fingerprint of the list.
        fingerprint: String,
    },
    /// The presence and age of every secret ctl rotates or renews (never a value).
    Status,
    /// The blind-RSA issuer keys of every tier for a year, added to the token server's set.
    IssuerKeys {
        /// The year (default: this year).
        #[arg(long)]
        year: Option<i64>,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum ProvidersCmd {
    /// Every provider type with what azctl does through it and its fields.
    Types,
    /// The environment's providers: their types and fields (secret fields by name only).
    List,
    /// Add a provider: a name you pick, its type, the type's fields (`--set field=value`, once per
    /// field; `--set field=-` reads a secret from stdin).
    Add {
        name: String,
        /// The provider type (`azctl providers types`).
        #[arg(long = "type")]
        kind: String,
        #[arg(long = "set", value_name = "FIELD=VALUE")]
        set: Vec<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Change fields of a provider (`--set field=value`; an empty value clears a field that is
    /// no secret, `--set field=-` reads a secret from stdin).
    Set {
        name: String,
        #[arg(long = "set", value_name = "FIELD=VALUE")]
        set: Vec<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove a provider from this computer's configuration (its secrets stay in the secrets
    /// repo).
    Remove {
        name: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Every server provider's servers next to ours (the providers with an API).
    Status {
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum LbCmd {
    Sync {
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum DnsCmd {
    Rdns {
        #[arg(long)]
        dry_run: bool,
    },
    /// The failover domain (D36, §7.12): `enable`, `disable`, `status`.
    Failover {
        #[command(subcommand)]
        cmd: FailoverCmd,
    },
    /// Which of the failover domain's DNS provider's APIs answers its token (read-only), and
    /// whether the provider's choice of API should change.
    Check,
    /// The names each node serves from a stale answer (its resolver's `dns.stale_names`, through
    /// the admin port), with the NXDOMAINs among them.
    Stale {
        /// One node (`n3` or `3`); all of them by default.
        #[arg(long)]
        node: Option<String>,
    },
    /// "This name really does not exist any more - forget it": the signed node_config row
    /// `dns_forget:<name>`; the nodes drop its stale answer at their next poll.
    Forget {
        name: String,
        /// Only this node (`n3` or `3`).
        #[arg(long)]
        node: Option<String>,
        /// Every node (the default).
        #[arg(long)]
        all: bool,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum FailoverCmd {
    /// The node records at the failover domain's DNS provider, the failover certificate, then the signed node_config row:
    /// every credential refresh names n<ID>.<failover domain> too.
    Enable {
        #[arg(long)]
        dry_run: bool,
    },
    /// The node_config row emptied: refreshes stop naming the failover domain (records and
    /// certificates stay).
    Disable {
        #[arg(long)]
        dry_run: bool,
    },
    /// The zone, the token, the row, the records and every block's failover certificate.
    Status,
}

#[derive(Subcommand, Debug)]
pub enum NodeTokenCmd {
    /// A fresh 7-day token, sealed into node_tokens, for every node whose newest one ends within
    /// 4 days or that has none on record; the nodes take it within 10 minutes.
    Renew {
        #[arg(long)]
        dry_run: bool,
    },
    /// A fresh token for one node, handed to it over its admin API and signed with the token
    /// master: for a node whose own token is refused (a database made again, tokens rotated).
    Give {
        node: String,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum FirewallCmd {
    /// The server providers' firewalls in front of the nodes, as each provider's type lays them out
    /// (rules per server, or one firewall per block).
    Sync {
        /// Only this block's nodes.
        #[arg(long)]
        block: Option<String>,
        /// Where you work from (a CIDR, repeatable; default: envs.<env>.admin_from).
        #[arg(long)]
        admin_from: Vec<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Per node: its provider's firewall, the node firewall (node.toml `[firewall]`), and
    /// what stands in front of it; a warning for a block with a node that has neither. Read-only.
    Status {
        /// Only this block's nodes.
        #[arg(long)]
        block: Option<String>,
    },
    /// The node firewall (node.toml `[firewall]`) on or off on running nodes, one after the
    /// other. Each gets a signed order, azctl gets in again and says yes. Without that yes the
    /// node has its settings from before back after ten minutes.
    Set {
        /// This node (`n3` or `3`).
        #[arg(long)]
        node: Option<String>,
        /// Every node of this block.
        #[arg(long)]
        block: Option<String>,
        /// `true` or `false`.
        #[arg(long)]
        enabled: Option<bool>,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum VswitchCmd {
    /// Put the block's nodes (or one node) on the vSwitch, or take them off it (`--off`). Order
    /// the private network at the provider and attach the servers first (the plan says how).
    Set {
        /// The VLAN id the provider shows for the private network.
        #[arg(long)]
        vlan: Option<u16>,
        /// A private subnet: each node gets the subnet plus its id (10.42.0.0/24: n3 is 10.42.0.3).
        #[arg(long)]
        subnet: Option<String>,
        /// The vSwitch's MTU.
        #[arg(long, default_value_t = 1400)]
        mtu: u16,
        /// Only this block's nodes.
        #[arg(long)]
        block: Option<String>,
        /// Only this node (`n3` or `3`), with `--address` or the subnet.
        #[arg(long)]
        node: Option<String>,
        /// The node's address with its prefix (10.42.0.13/24), with `--node`.
        #[arg(long)]
        address: Option<String>,
        /// Off the vSwitch: the rows emptied first (the peers go back to the public addresses),
        /// then [vswitch] removed.
        #[arg(long)]
        off: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Per node: the signed row, what its VLAN reports, whether the peers dial it there.
    Status {
        #[arg(long)]
        block: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum CertCmd {
    /// Issue `*.<domain>` and `<domain>` and seal the certificate into tls_certs for every block.
    Issue {
        /// Let's Encrypt's staging CA (nodes need its root in node.toml `[tls] extra_roots`).
        #[arg(long)]
        staging: bool,
        /// Another ACME directory URL.
        #[arg(long)]
        directory: Option<String>,
        /// The failover domain's certificate (D36): DNS-01 at its DNS provider, into tls_domain_certs.
        #[arg(long)]
        failover: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Issue again when a block's certificate is two thirds through its life or missing.
    Renew {
        #[arg(long)]
        staging: bool,
        #[arg(long)]
        directory: Option<String>,
        /// The failover domain's certificate (D36); not configured: nothing to do.
        #[arg(long)]
        failover: bool,
        /// Issue even when nothing is due.
        #[arg(long)]
        force: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Every block's certificate: valid until, days left, whether renewal is due.
    Status,
    /// `renew` and `renew --failover` every day on this machine: a launchd agent (macOS) or a
    /// systemd user timer, written; the plan names the command that loads it.
    Schedule {
        #[arg(long)]
        dry_run: bool,
    },
    /// A certificate from elsewhere: the chain and its key as PEM files.
    Import {
        #[arg(long)]
        cert: std::path::PathBuf,
        #[arg(long)]
        key: std::path::PathBuf,
        #[arg(long)]
        dry_run: bool,
    },
    /// The nodes' own certificates, renewed by the token server: the ACME account and its key for
    /// the Worker, then the CAA and `_acme-challenge` CNAME records, printed and checked over DNS.
    /// Nothing in DNS is changed; `--enable` switches the renewal on once every check passed.
    Setup {
        /// The challenge zone the CNAMEs point into (default: the token Worker's CHALLENGE_ZONE).
        #[arg(long)]
        challenge_zone: Option<String>,
        /// The DNS-over-HTTPS resolver the records are checked at (JSON).
        #[arg(long)]
        resolver: Option<String>,
        /// Another ACME directory URL (default Let's Encrypt's).
        #[arg(long)]
        directory: Option<String>,
        /// Set the signed node_config `tls_domains` once every check passed.
        #[arg(long)]
        enable: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Delete the shared certificate rows (and their sealed keys) once every node has its own.
    RetireShared {
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum ReleaseCmd {
    /// Commit `releases/<tag>/release.toml` (the release decisions every manifest of the tag
    /// carries) and tag the commit; CI and the owner's machine then build the tag.
    Prepare {
        tag: String,
        /// The lowest version a node that ran this release may ever run again.
        #[arg(long)]
        floor: String,
        /// The lowest running version that hands over to this release directly.
        #[arg(long)]
        min_from: String,
        /// The lowest approver list a node running this release accepts.
        #[arg(long, default_value_t = 1)]
        approvers_min: u64,
    },
    /// Sign a downgrade permission for one older release (`azctl rollback --permission <file>`):
    /// init stages a version below a node's floor only with it.
    AllowDowngrade {
        version: String,
        /// Where the permission is written.
        #[arg(long)]
        out: std::path::PathBuf,
        /// With the sealed dev key; else the Keychain's release key.
        #[arg(long)]
        dev: bool,
        /// The dev key's passphrase from one line of stdin (what the GUI does).
        #[arg(long)]
        passphrase_stdin: bool,
    },
    /// On the offline machine: sign an image's `manifest.json` (then `azctl image sign --signature`
    /// on the owner's machine), or a downgrade permission, with the key of a sealed export. What is
    /// signed is printed before the passphrase is asked for. Needs no network and no settings.
    OfflineSign {
        /// The manifest, as `azctl image sign --dry-run` checked it on the owner's machine.
        #[arg(required_unless_present = "downgrade", conflicts_with = "downgrade")]
        manifest: Option<std::path::PathBuf>,
        /// Sign a downgrade permission for this version instead.
        #[arg(long)]
        downgrade: Option<String>,
        /// The key's sealed export (`release key new --offline-export`).
        #[arg(long)]
        key: std::path::PathBuf,
        /// Where the signature goes; a file that is there is never written over.
        #[arg(long)]
        out: std::path::PathBuf,
        #[arg(long)]
        passphrase_stdin: bool,
    },
    /// The release keys: a new one with its 2-of-3 shares, one rebuilt from two shares, their state.
    Key {
        #[command(subcommand)]
        cmd: ReleaseKeyCmd,
    },
}

#[derive(Subcommand, Debug)]
pub enum ReleaseKeyCmd {
    /// A new release key: the seed split 2 of 3 (share A comes with the phone's pairing), share B
    /// sealed under its own passphrase into a file, share C printed. The key goes into the macOS
    /// Keychain behind a fingerprint; `--dev` makes the sealed dev key of a dev build instead.
    /// `--offline-export <file>` makes a whole key on the offline machine (the next key, or the
    /// offline signer's).
    New {
        #[arg(long)]
        dev: bool,
        /// Where share B goes (removable media in the safe).
        #[arg(long, required_unless_present = "offline_export")]
        share_b: Option<std::path::PathBuf>,
        /// Where share C's text goes for printing (default: the terminal; required under --json).
        #[arg(long)]
        share_c: Option<std::path::PathBuf>,
        #[arg(long)]
        offline_export: Option<std::path::PathBuf>,
        #[arg(long)]
        passphrase_stdin: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// The release key rebuilt from any two shares (a sealed share file asks for its passphrase),
    /// checked against the public key the shares name.
    Import {
        #[arg(long)]
        dev: bool,
        #[arg(
            long = "share",
            required_unless_present = "export",
            conflicts_with = "export"
        )]
        shares: Vec<std::path::PathBuf>,
        /// The rotation: the next key's sealed export becomes the key of this computer.
        #[arg(long, requires = "share_b")]
        export: Option<std::path::PathBuf>,
        /// With `--export`: where the shares B and C of the key go, as for `release key new`.
        #[arg(long, requires = "export")]
        share_b: Option<std::path::PathBuf>,
        #[arg(long, requires = "export")]
        share_c: Option<std::path::PathBuf>,
        #[arg(long)]
        passphrase_stdin: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// The dev key, the compiled-in current and next keys, the Keychain.
    Status,
    /// Remove the release key from this computer's Keychain: only its shares or its export bring it
    /// back.
    Forget {
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum PairCmd {
    /// The phones paired with this computer, and whether each is in the approver list.
    List,
    /// This computer no longer lets the phone in (it stays in the approver list until removed).
    Forget { device_id: String },
}

/// Which signatures an approver-list change gathers.
#[derive(clap::Args, Debug)]
pub struct CosignArgs {
    /// Do not sign with this computer's release key (the offline next key and a phone sign).
    #[arg(long)]
    no_release: bool,
    /// With the sealed dev key; else the Keychain's release key.
    #[arg(long)]
    dev: bool,
    /// The dev key's passphrase from one line of stdin.
    #[arg(long)]
    passphrase_stdin: bool,
    /// Signature lines made elsewhere: the offline next key's (`approvers sign-next`), or the
    /// file an earlier run kept.
    #[arg(long = "sig")]
    sigs: Vec<std::path::PathBuf>,
    /// Ask a current approver to sign on its phone.
    #[arg(long)]
    ask_phone: bool,
    /// The list an earlier run kept for the offline machine: signed again exactly as it is.
    #[arg(long)]
    doc: Option<std::path::PathBuf>,
}

#[derive(Subcommand, Debug)]
pub enum ApproversCmd {
    /// The current list (walked from the genesis), the paired phones, this computer.
    List,
    /// A paired phone becomes an approver.
    Add {
        device_id: String,
        #[command(flatten)]
        cosign: CosignArgs,
    },
    /// An approver leaves the list (never the last one: `replace` a lost phone).
    Remove {
        device_id: String,
        #[command(flatten)]
        cosign: CosignArgs,
    },
    /// A lost phone leaves and a paired one comes, in one list (this computer and the offline
    /// next key sign it).
    Replace {
        remove: String,
        add: String,
        #[command(flatten)]
        cosign: CosignArgs,
    },
    /// On the offline machine: the next key's signature line over a kept list.
    SignNext {
        doc: std::path::PathBuf,
        /// The next key's offline export.
        #[arg(long)]
        key: std::path::PathBuf,
        /// Where the line goes (default: stdout).
        #[arg(long)]
        out: Option<std::path::PathBuf>,
        #[arg(long)]
        passphrase_stdin: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum ImageCmd {
    /// The images in the control database, newest first, with their state and approvals.
    List,
    /// A CI artifact (a run's, from GitHub, or a directory) into the staging directory, checked:
    /// SHA256SUMS, the manifest, commit = tag, inputs = pins, a new ordered version, registered
    /// profiles with equal device sets, the size cap, every chunk's hash.
    ImportCi {
        image_slug: String,
        version: String,
        /// The GitHub Actions run of iso-image.yml.
        #[arg(long)]
        run: Option<String>,
        /// A directory holding the artifact instead.
        #[arg(long)]
        dir: Option<std::path::PathBuf>,
    },
    /// The local build at the tag (`azctl build --image <slug>`) against CI's artifact.
    Reproduce { image_slug: String, version: String },
    /// Every check again from the files, then the signature (`--dev`: the sealed dev key).
    Sign {
        image_slug: String,
        version: String,
        #[arg(long)]
        dev: bool,
        /// The signature the offline signer made of this manifest (`release offline-sign`), instead
        /// of the key in the Keychain.
        #[arg(long)]
        signature: Option<std::path::PathBuf>,
        #[arg(long)]
        passphrase_stdin: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// The signed image's chunks into release_blobs, then its rows (state uploaded).
    Upload {
        image_slug: String,
        version: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Everything read back as a node reads it (state verified).
    Verify {
        image_slug: String,
        version: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// A verified image goes live; a release image only with a phone's approval.
    Activate {
        image_slug: String,
        version: String,
        /// The phone's approval (azlin-activate-v1), collected by the GUI.
        #[arg(long)]
        approval: Option<std::path::PathBuf>,
        /// Ask a paired approver's phone now and wait for it (two minutes), instead of a file.
        #[arg(long, conflicts_with = "approval")]
        ask_phone: bool,
        /// The version again: activation is never a slip.
        #[arg(long, default_value = "")]
        confirm: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// The signed image straight to a node's admin port (a fix during a control-plane outage).
    Push {
        image_slug: String,
        version: String,
        #[arg(long)]
        node: String,
        #[arg(long)]
        approval: Option<std::path::PathBuf>,
        /// Ask a paired approver's phone now and wait for it (two minutes), instead of a file.
        #[arg(long, conflicts_with = "approval")]
        ask_phone: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// A new server's boot media from the control database, checked against the signed manifest.
    Media {
        image_slug: String,
        version: String,
        #[arg(long)]
        iso: bool,
        #[arg(long)]
        disk: bool,
    },
    /// The image retired: no node may be told to run it.
    Retire {
        image_slug: String,
        version: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// The chunks no node can need (a plan unless --apply).
    Gc {
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum TrialCmd {
    Report,
}

#[derive(Subcommand, Debug)]
pub enum VoucherCmd {
    /// The issued vouchers (hashes, never a code) and how many were redeemed.
    List,
    Issue {
        #[arg(long)]
        tier: Option<String>,
        #[arg(long, default_value_t = 0)]
        months: i64,
        /// Value in cents (instead of months).
        #[arg(long, default_value_t = 0)]
        value: i64,
        #[arg(long, default_value_t = 1)]
        count: u32,
        #[arg(long, default_value = "cash")]
        channel: String,
        #[arg(long)]
        pdf: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum RolloutCmd {
    /// Set `desired_release` canary first, one node per block, behind the health gate; waits for each
    /// node to come back on the new release and soak before the next one.
    Start {
        version: String,
        #[arg(long)]
        block: Option<String>,
        #[arg(long)]
        dry_run: bool,
        /// Seconds to wait for a node to report the new release (then the rollout stops).
        #[arg(long, default_value_t = 1800)]
        wait_secs: u64,
        /// Healthy seconds on the new release before the next node (§7.6: 10 minutes).
        #[arg(long, default_value_t = 600)]
        soak_secs: u64,
        /// Set desired_release on the first node only and return at once.
        #[arg(long)]
        no_wait: bool,
    },
    /// Freeze every rollout (nodes stop picking up desired_release changes; start refuses to run).
    Halt {
        #[arg(long, default_value = "operator halt")]
        reason: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Lift the halt.
    Resume {
        #[arg(long)]
        dry_run: bool,
    },
    /// Desired against running release per node, the halt flag, recent rollout actions.
    Status,
}

#[derive(Subcommand, Debug)]
pub enum IncidentCmd {
    /// One drive's recent lockdowns, restores, member changes, revocations and node events.
    Drive { id: String },
    /// Every drive's lockdowns, revocations, restores and token reuse of the last days, and the
    /// opt-in client error counts.
    List {
        #[arg(long, default_value = "7", value_parser = days_arg)]
        days: azlin_proto::units::Days,
    },
}

#[derive(Subcommand, Debug)]
pub enum LinkCmd {
    /// Block a public link that was reported. The other links stay open.
    Block {
        /// The 12 characters behind /l/ in its address.
        link_id: String,
        /// The account it belongs to: 32 digits. Without it the link is one of a drive on the old servers.
        #[arg(long, conflicts_with_all = ["reason", "report"])]
        account: Option<azlin_regbase::AccountId>,
        #[arg(long, default_value = "notice (DSA Art. 16)")]
        reason: String,
        /// The content report this acts on, if any.
        #[arg(long)]
        report: Option<i64>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Let a blocked link open again.
    Unblock {
        link_id: String,
        /// The account it belongs to: 32 digits. Without it the link is one of a drive on the old servers.
        #[arg(long)]
        account: Option<azlin_regbase::AccountId>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Every block, newest first.
    List,
}

#[derive(Subcommand, Debug)]
pub enum OverflowCmd {
    /// Create the overflow block: the block row, the sealed remote credentials, 3 cloud VMs (dev: 3 processes).
    Up {
        #[arg(long, default_value = "b-overflow")]
        name: String,
        #[arg(long, default_value = "2+1")]
        layout: String,
        /// The external S3 endpoint; default: the object-storage provider's `endpoint`.
        #[arg(long)]
        endpoint: Option<String>,
        /// Default: the object-storage provider's `bucket`.
        #[arg(long)]
        bucket: Option<String>,
        /// Default: the object-storage provider's `access_key`.
        #[arg(long)]
        access_key: Option<String>,
        /// Default: the object-storage provider's `secret_key` from the secrets repo (keeps the
        /// secret off the command line); `-` reads it from stdin.
        #[arg(long)]
        secret_key: Option<azlin_proto::Secret<String>>,
        /// The provider of type s3-compatible the flags fall back to (default: the environment's
        /// only object-storage provider).
        #[arg(long)]
        storage: Option<String>,
        /// The provider that creates the block's virtual servers (default: the only one that can).
        #[arg(long)]
        provider: Option<String>,
        /// The servers' type (default: the provider's `server_type`).
        #[arg(long)]
        server_type: Option<String>,
        /// Where they go (default: the provider's `location`).
        #[arg(long)]
        location: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Write, read back and delete test objects through the overflow block; recorded for `trial report`.
    Drill {
        #[arg(long)]
        block: Option<String>,
        #[arg(long, default_value_t = 20)]
        objects: usize,
        /// Bytes per object.
        #[arg(long, default_value_t = 1_048_576)]
        size: usize,
    },
}

#[derive(Subcommand, Debug)]
pub enum OffsiteCmd {
    /// The copier's state on a node: the lag, what it copied, the last error, a restore's progress.
    Status {
        #[arg(long)]
        node: String,
    },
    /// Puts back the chunks of an object that no longer read, from their range in the copy.
    Repair {
        #[arg(long)]
        node: String,
        #[arg(long)]
        bucket: String,
        #[arg(long)]
        key: String,
        /// The plan only: what it reads and writes back (nothing is changed).
        #[arg(long)]
        dry_run: bool,
    },
    /// Writes every live object of the copy into a new server through its normal write path.
    /// With --wait, every bucket it wrote is announced to its devices when it is done (see
    /// `offsite announce`).
    Restore {
        #[arg(long)]
        node: String,
        /// Wait until the restore is done, show its totals and announce it.
        #[arg(long)]
        wait: bool,
    },
    /// Announces a restore to the devices of the buckets it covered (signed, one epoch up): they
    /// take the older index they meet as this restore and send again what it lacks, instead of
    /// refusing it as a rollback. `restore --wait` does it itself.
    Announce {
        /// A bucket (repeat for more).
        #[arg(long)]
        bucket: Vec<String>,
        /// Every bucket of this server's block.
        #[arg(long)]
        node: Option<String>,
        /// The moment the restored data is from (RFC 3339 or unix seconds), when known.
        #[arg(long)]
        as_of: Option<String>,
        /// The plan only: the buckets it would announce.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum BackupCmd {
    /// Exports every table of Turso, compressed and encrypted to the secrets repo's recipients.
    Export {
        /// The file (default `turso-<env>-<date>.azlb` here).
        #[arg(long, conflicts_with = "dir")]
        out: Option<std::path::PathBuf>,
        /// A folder for it under its default name, where exports older than the environment's
        /// `backup_keep_days` are deleted (the newest always stays).
        #[arg(long)]
        dir: Option<std::path::PathBuf>,
        /// Also upload it to the off-site target (`backups/`), where exports older than the
        /// environment's `backup_keep_days` are deleted (the newest always stays).
        #[arg(long)]
        offsite: bool,
        /// The off-site target's URL (default: the secrets repo's `<env>/offsite.url`).
        #[arg(long)]
        to: Option<String>,
    },
    /// `export --offsite` every day on this machine at the environment's `backup_at` (03:30 by
    /// default), into <config>/backups/<env>: a launchd agent (macOS) or a systemd user timer,
    /// written; the plan names the command that loads it.
    Schedule {
        #[arg(long)]
        dry_run: bool,
    },
    /// Opens an export, loads it into an in-memory SQLite and checks every table's rows.
    Drill {
        #[arg(long)]
        from: std::path::PathBuf,
    },
    /// Loads an export into the Turso database of another environment (a fresh one).
    Restore {
        #[arg(long)]
        from: std::path::PathBuf,
        /// The environment whose Turso database receives it.
        #[arg(long)]
        into_env: String,
        /// Restore even when the target holds rows.
        #[arg(long)]
        force: bool,
        /// The short name of the key that signed the backup, when another computer or a server made
        /// it. The refusal without it names the key.
        #[arg(long, value_name = "KEY")]
        maker: Option<String>,
        /// Restore although the token master in this computer's keychain signed none of the servers
        /// in the backup, because the one that did is lost. azctl leaves these servers and clusters
        /// out afterwards.
        #[arg(long)]
        token_master_lost: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum ReportsCmd {
    /// All reports, newest first.
    All,
    /// One report, the public link it names and the blocks on that link.
    Show { id: i64 },
    /// Record a notice received by mail (the report form's stand-in) as an open report.
    Add {
        /// The reported link's URL.
        #[arg(long)]
        url: String,
        #[arg(long)]
        reason: String,
        /// csam | copyright | other.
        #[arg(long, default_value = "other")]
        category: String,
        #[arg(long)]
        reporter_name: Option<String>,
        #[arg(long)]
        reporter_email: Option<String>,
    },
    /// Decide a report: `--block` blocks the reported link (Art. 16-17).
    Decide {
        id: i64,
        decision: String,
        #[arg(long)]
        block: bool,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum PricesCmd {
    /// The active ladder, every signed version, the changes, the drafts, the capacity, the margins.
    Show,
    /// The drafts: list, show, seed, compute, set, delete.
    Draft {
        #[command(subcommand)]
        cmd: PriceDraftCmd,
    },
    /// The ladder function over the competitor table: every size, the tiers, the margins, the
    /// worst case, a what-if and the charts. Changes nothing.
    Compute {
        /// Ladder parameters as JSON (default: the suggested ones).
        #[arg(long)]
        params: Option<std::path::PathBuf>,
        /// A signed competitor table's version (default: the newest).
        #[arg(long)]
        competitors: Option<u64>,
        /// The what-if's mix, `100GB:30,1TB:20,...` in percent.
        #[arg(long)]
        mix: Option<String>,
        #[arg(long, default_value_t = 100)]
        customers: u32,
        /// The share paying yearly, permille.
        #[arg(long, default_value_t = 400)]
        yearly_permille: u32,
        /// The average fill, permille.
        #[arg(long, default_value_t = 300)]
        fill_permille: u32,
        /// Compute without the database (the seed competitor table).
        #[arg(long)]
        offline: bool,
        /// The fill at which the floor makes no loss, per cent.
        #[arg(long)]
        floor_fill: Option<f64>,
        /// The margin the floor keeps at that fill, per cent.
        #[arg(long)]
        floor_margin: Option<f64>,
        /// What a stored TB costs a month, EUR.
        #[arg(long)]
        cost_per_tb: Option<f64>,
        /// The undercut up to each size, `200GB:25,2TB:10` (per cent).
        #[arg(long)]
        undercut: Option<String>,
        /// The cents prices end in, `49,99`.
        #[arg(long)]
        endings: Option<String>,
    },
    /// The dry run of a draft against the active version.
    Plan {
        name: String,
        /// When new customers start buying from it: now, YYYY-MM-DD or an RFC 3339 time.
        #[arg(long)]
        from: Option<String>,
        /// The currencies its euro rows are frozen into: all (every local currency of the
        /// payment methods registry), none, or a list like PLN,CHF.
        #[arg(long)]
        currencies: Option<String>,
    },
    /// Sign a draft as the next version, for new customers from `--from` (default: now).
    Apply {
        name: String,
        #[arg(long)]
        from: Option<String>,
        /// When it stops pricing new checkouts (the version before takes over).
        #[arg(long)]
        until: Option<String>,
        /// The currencies its euro rows are frozen into: all, none, or a list like PLN,CHF.
        #[arg(long)]
        currencies: Option<String>,
        #[arg(long)]
        dry_run: bool,
        /// The `draft_hash` of the plan that was confirmed: another draft is refused.
        #[arg(long)]
        draft_hash: Option<String>,
    },
    /// The exchange rates the next signed version freezes its other currencies at: the built-in
    /// ECB rates unless stored here. `--ecb` fetches today's from the ECB (only when asked).
    Rates {
        #[arg(long)]
        ecb: bool,
        /// A rate of your own, `PLN=4.37` (units per euro); repeatable.
        #[arg(long)]
        set: Vec<String>,
        /// The day of the `--set` rates (default: today).
        #[arg(long)]
        date: Option<String>,
        /// Where the `--set` rates come from.
        #[arg(long)]
        source: Option<String>,
        /// Forget the stored rates: the built-in ones count again.
        #[arg(long)]
        reset: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Move the customers of one version to another's prices from a date, after the notice.
    Schedule {
        #[arg(long)]
        from_version: u64,
        #[arg(long)]
        to_version: u64,
        /// When renewals pay the new prices: YYYY-MM-DD or an RFC 3339 time.
        #[arg(long)]
        effective: String,
        /// When customers are told (default: now; never earlier).
        #[arg(long)]
        announce: Option<String>,
        /// Only these tiers (default: every tier of the old version).
        #[arg(long, value_delimiter = ',')]
        tiers: Vec<String>,
        #[arg(long, default_value = "")]
        note: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// The signed competitor tables: show, seed, apply a file.
    Competitors {
        #[command(subcommand)]
        cmd: CompetitorsCmd,
    },
}

#[derive(Subcommand, Debug)]
pub enum PriceDraftCmd {
    List,
    Show {
        name: String,
    },
    /// The seed drafts: default (the ladder function), decided, strict, competitive.
    Seed {
        #[arg(long)]
        dry_run: bool,
    },
    /// The ladder function's tiers as the draft `name`.
    Compute {
        name: String,
        #[arg(long)]
        params: Option<std::path::PathBuf>,
        #[arg(long)]
        competitors: Option<u64>,
        #[arg(long)]
        floor_fill: Option<f64>,
        #[arg(long)]
        floor_margin: Option<f64>,
        #[arg(long)]
        cost_per_tb: Option<f64>,
        #[arg(long)]
        undercut: Option<String>,
        #[arg(long)]
        endings: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// A ladder written by hand (JSON) as the draft `name`.
    Set {
        name: String,
        #[arg(long)]
        file: std::path::PathBuf,
        #[arg(long)]
        dry_run: bool,
    },
    Delete {
        name: String,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum CompetitorsCmd {
    /// The newest signed table and its versions.
    Show,
    /// Sign the seed table (prices read on 2026-10-14) as the next version.
    Seed {
        #[arg(long)]
        dry_run: bool,
    },
    /// Sign a table from a JSON file as the next version.
    Apply {
        #[arg(long)]
        file: std::path::PathBuf,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum GoliveCmd {
    /// The payments: every line is right, or says what fixes it. Asks Stripe with the stored key and changes nothing.
    Payments,
}

#[derive(Subcommand, Debug)]
pub enum AccountCmd {
    /// A plan for somebody who has no account yet: a link that opens one account. A new cluster takes nobody without it.
    Invite(account_invite::InviteArgs),
    /// Another plan for an account that is there: more space, more seats, another end or none. Only what is named changes.
    Set(account_set::SetArgs),
    #[command(flatten)]
    Order(account_order::OrderCmd),
}

#[derive(Subcommand, Debug)]
pub enum PayCmd {
    /// One run: reads what the payment companies sent, and brings the storage what was paid for. A timer starts it every minute.
    Deliver {
        /// The payments site, e.g. https://pay.example
        #[arg(long)]
        site: String,
        /// The azlin:// line of the storage (`azctl map address` shows it).
        #[arg(long)]
        storage: String,
        /// The file with the key that the site takes this command with.
        #[arg(long)]
        key_file: std::path::PathBuf,
        /// Where this computer keeps the list of the servers between two runs.
        #[arg(long)]
        folder: std::path::PathBuf,
    },
    /// After the payments key was stolen and the site has a new one: every account gets a new entitlement.
    SignAgain {
        #[arg(long)]
        site: String,
        #[arg(long)]
        key_file: std::path::PathBuf,
    },
}

#[derive(Subcommand, Debug)]
pub enum PaymentsCmd {
    /// The reversals of the last days (open ones first) with their checkout; `--all` every kind.
    List {
        /// Every kind (`paid` and `declined` too).
        #[arg(long)]
        all: bool,
        /// One kind: paid | declined | sepa_return | chargeback | refund.
        #[arg(long)]
        kind: Option<String>,
        #[arg(long, default_value = "90", value_parser = days_arg)]
        days: azlin_proto::units::Days,
    },
    /// A customer wants money back: the order, its payments, what is known of who paid and what can go back. For a drive of the old
    /// servers also the hours and bytes it stored. Without a month and a key: the orders that were ended and whose money is not back.
    /// Changes nothing.
    #[command(group = clap::ArgGroup::new("where").args(["account", "months"]))]
    Case {
        /// The account key he sent, for a drive on the old servers (AzDrive, "Copy account key").
        account: Option<String>,
        /// The number of a month that his app put on his account; once for each month.
        #[arg(long = "month", requires = "order")]
        months: Vec<azlin_token::ending_months::MonthNumber>,
        /// The number of the order, from the receipt.
        #[arg(long, requires = "where")]
        order: Option<String>,
    },
    /// One event, its checkout, the checkout's other events, its mandate's reversals.
    Show { id: i64 },
    /// Record that a reversal's loss is accepted (§18.2: a reversal costs at most one period).
    Accept {
        id: i64,
        #[arg(long)]
        note: Option<String>,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Record that a late payment was served by hand, or is kept on purpose: it no longer counts for the
    /// `late-payment` page, which resolves once none is left. No refund is asked. Only a payment that still
    /// waits takes it: one a refund booked after it answers is refused, and the refusal names the one that waits.
    Keep {
        /// The late `paid` event (`payments list --kind paid`).
        id: i64,
        /// Why (kept with the decision).
        #[arg(long)]
        note: Option<String>,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// No more period tokens for the event's mandate (the plan's rule for a repeat, §18.2).
    StopMandate {
        id: i64,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Undo a reversal that did not stand (a refund that failed, a dispute the merchant won, a
    /// failure event of an earlier attempt that reversed a paid checkout): books the correction and
    /// approves the checkout again once no other reversal of it stands.
    Restore {
        id: i64,
        /// Why (kept in the audit row).
        #[arg(long)]
        note: Option<String>,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Cash by post (CONTRACT cash v1): read, activate or reject a customer's activation code.
    Cash {
        #[command(subcommand)]
        cmd: CashCmd,
    },
    /// The payments and reversals in another currency still waiting for their euros.
    Unsettled,
    /// Refunds a payment (`paid` event) at its provider, once per payment; the provider's webhook then
    /// books the refund as a reversal. Without `--amount` the order ends: what was not used goes back, and
    /// the months it gave end where `--month` or `--account` says. A part of it (`--amount`) leaves the order running.
    Refund {
        /// The `paid` payment event (`payments list --all`).
        id: i64,
        /// The provider's payment, where the checkout has several (a renewal's months).
        #[arg(long)]
        payment: Option<String>,
        /// The amount, in the checkout's currency (`12.50`); default what was not used (`payments case`).
        #[arg(long)]
        amount: Option<String>,
        /// The number of a month that the customer's app put on his account; once for each month. Its days go off that account.
        #[arg(long = "month", conflicts_with = "account")]
        months: Vec<azlin_token::ending_months::MonthNumber>,
        /// The account key of a drive on the old servers: the months of the order end there; `none` when nobody can say where
        /// they are: then they count as used.
        #[arg(long)]
        account: Option<String>,
        /// Ask again for a refund whose answer was lost (its request is on record): the provider
        /// gets the same key, so the amount is the one asked before (`--amount`), on the day of
        /// that ask; a refund booked since is not asked again. Look at the provider's dashboard
        /// first.
        #[arg(long)]
        retry: bool,
        /// Show the plan; ask nothing of the provider.
        #[arg(long)]
        dry_run: bool,
    },
    /// The euros of every payment, refund and chargeback in a dLocal or EBANX settlement report
    /// (settled in euros), each event once; a report imported again changes nothing.
    ImportSettlement {
        /// ebanx | dlocal
        provider: String,
        /// The report (CSV) as the provider sends it.
        file: std::path::PathBuf,
        /// Show what it would record; record nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// What a dLocal or EBANX settlement report says against the books, offline and read-only: the
    /// rows the provider reports that no payment event of ours stands for (a refund or a dispute
    /// whose webhook never booked), the rows that wait for `import-settlement` and the ones that
    /// differ.
    Reconcile {
        /// ebanx | dlocal
        provider: String,
        /// The report (CSV) as the provider sends it.
        file: std::path::PathBuf,
    },
    /// The euros a payment in another currency became, from the provider's settlement report
    /// (dLocal, EBANX: their APIs do not say); the books post it with them.
    Settle {
        /// The payment event (`payments unsettled` lists them).
        id: i64,
        /// The euros, as the report says (`59.50`).
        #[arg(long)]
        eur: String,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum DrivesCmd {
    /// Every banned drive: the reason, the grace's end, locked or not.
    Bans,
    /// Ban a drive: its share and presigned links stop at once, it reads (never writes) until
    /// the grace ends, then it locks; the app shows the reason and the hours left.
    Ban {
        drive: String,
        /// Shown to the user: one line, up to 300 characters.
        #[arg(long)]
        reason: String,
        /// Hours the drive still reads (0: it locks at once; at most 720), counted from the
        /// confirmation.
        #[arg(long)]
        grace: i64,
        /// Ban although the drive's share manifests could not be listed: they are not blocked.
        #[arg(long)]
        without_share_blocks: bool,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Lift a ban before its end (or within 30 days after it, while the bucket is not purged).
    Unban {
        drive: String,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Delete the objects behind a reported share link (`--share <the link, with its #k=...>`)
    /// or given keys (`--key <key>`, repeated); each is blocked for every node too.
    DeleteObjects {
        drive: String,
        #[arg(long)]
        share: Option<String>,
        #[arg(long = "key")]
        keys: Vec<String>,
        /// Why (the drive's log keeps it with the operator).
        #[arg(long)]
        reason: String,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum ArchiveCmd {
    /// The review list: every unpaid drive with its timeline (grace, read-only, the day it locks),
    /// every locked one with its archive, and what to do next; the tasks first in mind.
    #[command(alias = "review")]
    List,
    /// Copy a locked drive's files as the nodes hold them (encrypted by its app, never opened) to
    /// a new folder on an offline disk: one file per object, a manifest with each one's BLAKE3,
    /// a summary signed by the token master. Its live copy stays until `verify` and
    /// `release-live`.
    Export {
        drive: String,
        /// The mounted disk's folder (`/Volumes/AZ-COLD-07`); the archive is a new folder in it.
        #[arg(long)]
        to: std::path::PathBuf,
        /// The disk's name as written on it; read from the path when it says (`/Volumes/<name>`).
        #[arg(long)]
        label: Option<String>,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Read an export back: the summary's signature, the manifest, every object's BLAKE3, and
    /// while the live copy exists, that it holds nothing the archive lacks. Whole, the index
    /// records it (MAC'd): what `release-live` needs.
    Verify {
        drive: String,
        /// The archive's folder; by default the one the index names.
        #[arg(long)]
        from: Option<std::path::PathBuf>,
    },
    /// Drop the live copy of a locked drive after a verified export: its files stay only on the
    /// offline disk - a move, not a deletion. The block's leader purges it through Raft.
    ReleaseLive {
        drive: String,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// The offline copy of a drive that its owner closed is erased by hand (`archive list` names the disk and the folder):
    /// say so, and the closing is at its end. Its owner sees it by the receipt of the closing.
    Erased {
        drive: String,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Bring a locked drive's files back from its disk once its owner proved it is theirs and
    /// paid (restore pending): every object written and read back, then the drive opens.
    Import {
        drive: String,
        /// The archive's folder on the mounted disk.
        #[arg(long)]
        from: std::path::PathBuf,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum CashCmd {
    /// The cash checkouts waiting for their money, and the ones that expired waiting.
    List,
    /// Read and check a code (`AZC1-...`, any case, spaces or dashes): its MAC, its checkout, the
    /// amount, the status.
    Show { code: String },
    /// The cash arrived: mark the checkout paid the provider's way; the customer's app finds its
    /// drive at its next poll (nobody tells the customer).
    Activate {
        code: String,
        /// The cents that arrived.
        #[arg(long)]
        received: i64,
        /// Activate although less arrived than the price.
        #[arg(long)]
        accept_short: bool,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Reject it; the customer's app shows the reason at its next poll.
    Reject {
        code: String,
        /// One line, up to 300 characters, shown to the customer.
        #[arg(long)]
        reason: String,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// The cash went back to the customer (an order that ends, a drive that could not be handed over):
    /// book the refund - a signed `refund` event, the mirror of `activate`'s `paid` - so the sales
    /// journal and the VAT return take the sale back and the checkout stops issuing months. It sends
    /// no money.
    Refund {
        code: String,
        /// The cents that go back; default what was not used (`payments case`).
        #[arg(long)]
        amount: Option<i64>,
        /// The number of a month that the customer's app put on his account; once for each month. Its days go off that account.
        #[arg(long = "month", conflicts_with = "account")]
        months: Vec<azlin_token::ending_months::MonthNumber>,
        /// The account key of a drive on the old servers: the months of the order end there; `none` when nobody can say where
        /// they are: then they count as used.
        #[arg(long)]
        account: Option<String>,
        /// Show the plan; post nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum SubmitCmd {
    /// The UStVA of a month or quarter (YYYY-MM, YYYY-Qn).
    Ustva {
        period: String,
        /// A corrected return (Kz 10).
        #[arg(long)]
        corrected: bool,
        /// The ELSTER certificate (.pfx); its PIN is asked at the send.
        #[arg(long)]
        certificate: Option<String>,
        /// A test transfer: accepted by ELSTER, never processed.
        #[arg(long)]
        test: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// The E-Bilanz of a year.
    Ebilanz {
        year: i64,
        #[arg(long)]
        certificate: Option<String>,
        #[arg(long)]
        test: bool,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum InvoiceCmd {
    /// Record a purchase invoice; a known supplier fills the VAT treatment and category.
    Add {
        #[arg(long)]
        supplier: String,
        /// The supplier's invoice number.
        #[arg(long)]
        number: String,
        /// The invoice's date (YYYY-MM-DD).
        #[arg(long)]
        day: String,
        /// The net amount in EUR (negative for a credit note).
        #[arg(long)]
        net: String,
        /// The VAT the invoice states, in EUR (default: 19 % or 7 % for a German one, else 0).
        #[arg(long)]
        vat: Option<String>,
        /// domestic-19 | domestic-7 | reverse-charge-eu | reverse-charge-foreign | eu-goods |
        /// exempt | none | foreign-vat
        #[arg(long)]
        treatment: Option<String>,
        /// hosting | software | domain | bank | payment-fees | insurance | dues | fees | legal |
        /// accounting | office | advertising | repair | asset | other
        #[arg(long)]
        category: Option<String>,
        /// The period the service covers (YYYY-MM-DD).
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        to: Option<String>,
        /// The asset of the register it bought (`server:12`, `disk:<tag>`).
        #[arg(long)]
        asset: Option<String>,
        /// The day it was paid (default: open).
        #[arg(long)]
        paid: Option<String>,
        /// What was bought, never a person's name.
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Cancel an invoice record (then record the right one).
    Storno {
        seq: i64,
        #[arg(long)]
        reason: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// An open invoice was paid.
    Paid {
        seq: i64,
        #[arg(long)]
        day: String,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum FinanceCmd {
    /// Revenue, net and VAT by month and country; the thresholds; the next deadlines.
    Summary {
        #[arg(long)]
        year: Option<i64>,
    },
    /// The UStVA's Kennzahlen of a month or a quarter (YYYY-MM, YYYY-Qn) for Mein ELSTER.
    Ustva {
        period: String,
        /// Kz 66, the input VAT of the period's cost invoices, in EUR.
        #[arg(long)]
        input_vat: Option<String>,
        /// Kz 39, the special prepayment credited (the year's last return), in EUR.
        #[arg(long)]
        special_prepayment: Option<String>,
        /// Write ELSTER's XML (Anmeldungssteuern) to this file, for Mein ELSTER's upload or ERiC.
        #[arg(long)]
        xml: Option<String>,
        /// A corrected return of a period filed already (Kz 10).
        #[arg(long)]
        corrected: bool,
    },
    /// The OSS return of a quarter (YYYY-Qn) and the BZSt portal's CSV.
    Oss {
        quarter: String,
        /// Write the CSV to this file.
        #[arg(long)]
        csv: Option<String>,
    },
    /// The DATEV batch (EXTF Buchungsstapel) for the tax advisor; one fiscal year per file.
    Datev {
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
        #[arg(long)]
        out: String,
    },
    /// The bookings between two days, and the check of the whole hash chain.
    Journal {
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        to: Option<String>,
    },
    /// Sales whose country evidence needs a look, conflicts, sales in blocked countries.
    Evidence {
        #[arg(long, default_value = "90", value_parser = days_arg)]
        days: azlin_proto::units::Days,
    },
    /// The rates table, the changes to come, the sales straddling one.
    Rates {
        /// Compare the table with the Commission's TEDB.
        #[arg(long)]
        check: bool,
    },
    /// The filing calendar with the amounts to pay.
    Deadlines,
    /// The monthly costs: the providers' servers, finance.toml's items, the month's actual costs from
    /// the books per stored TB and per customer; with --model the cost model's break-even and runway.
    Costs {
        /// The month (YYYY-MM; default: this one).
        #[arg(long)]
        month: Option<String>,
        /// Run the cost model (finance.toml [model]): one-time, yearly, monthly fixed, per
        /// server, per TB and per customer costs.
        #[arg(long)]
        model: bool,
        /// Paying customers for the model (default: counted in Turso).
        #[arg(long)]
        customers: Option<u64>,
        /// Cash at hand for the runway, in EUR.
        #[arg(long)]
        cash: Option<String>,
        /// How much of the one-time costs is paid already, in EUR.
        #[arg(long)]
        one_time_paid: Option<String>,
    },
    /// The asset register (Anlagenverzeichnis) of a year: cost, write-off, book values, disposals.
    Assets {
        #[arg(long)]
        year: Option<i64>,
    },
    /// Purchase invoices in the books journal (append-only).
    Invoice {
        #[command(subcommand)]
        cmd: InvoiceCmd,
    },
    /// A manual booking (capital paid in, a payout reaching the bank, a tax prepayment).
    Book {
        #[arg(long)]
        day: String,
        /// The SKR 04 account debited.
        #[arg(long)]
        debit: String,
        /// The SKR 04 account credited.
        #[arg(long)]
        credit: String,
        /// EUR (gross when --tax names a VAT).
        #[arg(long)]
        amount: String,
        /// The voucher (Belegfeld).
        #[arg(long)]
        doc: String,
        #[arg(long)]
        text: String,
        /// none | input-19 | input-7 | output-19 | output-7
        #[arg(long)]
        tax: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// The SKR 04 trial balance of a year and the books journal's chain check.
    Ledger {
        #[arg(long)]
        year: Option<i64>,
    },
    /// The year-end: balance sheet, income statement, corporate and trade tax, the UG reserve;
    /// --post books the provisions and freezes the year.
    Yearend {
        /// The year (default: last year).
        #[arg(long)]
        year: Option<i64>,
        #[arg(long)]
        post: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// The E-Bilanz as XBRL (taxonomy 6.9), with the dry run's checks.
    Ebilanz {
        #[arg(long)]
        year: Option<i64>,
        /// Where the XBRL instance goes.
        #[arg(long)]
        out: String,
        /// Also write ELSTER's transfer around it (for ERiC).
        #[arg(long)]
        elster: Option<String>,
    },
    /// The annual returns' figures: VAT (USt 2 A), corporate tax (KSt 1), trade tax (GewSt 1 A).
    Annual {
        #[arg(long)]
        year: Option<i64>,
    },
    /// The balance sheet to deposit with the Unternehmensregister (micro company).
    Deposit {
        #[arg(long)]
        year: Option<i64>,
        #[arg(long)]
        out: String,
    },
    /// The year's books as files: bookings, asset register, invoices (CSV) and the DATEV batch.
    Export {
        #[arg(long)]
        year: Option<i64>,
        /// The directory the files go into.
        #[arg(long)]
        out: String,
    },
    /// The ZM of a quarter (YYYY-Qn) and ELSTER's CSV import.
    Zm {
        quarter: String,
        #[arg(long)]
        csv: Option<String>,
    },
    /// Where our sales outside the EU stand against each country's and US state's own tax: the
    /// counters, the alerts, a jurisdiction's registration checklist.
    Jurisdictions {
        /// A jurisdiction's checklist and checkout rate (`GB`, `US-TX`).
        #[arg(long)]
        code: Option<String>,
        /// Fetch today's ECB reference rates (else finance.toml's).
        #[arg(long)]
        fx_ecb: bool,
    },
    /// Send a filing to ELSTER through ERiC (a build with the `eric` feature); --dry-run lets
    /// ERiC check it only.
    Submit {
        #[command(subcommand)]
        cmd: SubmitCmd,
    },
    /// The revenue-vs-cost projection, and the same months through a merchant of record.
    Project {
        #[arg(long)]
        months: Option<u32>,
        /// Paying subscribers at the start.
        #[arg(long)]
        start: Option<f64>,
        /// New subscribers in the first month.
        #[arg(long)]
        new: Option<f64>,
        /// Monthly growth of the new subscribers, per cent.
        #[arg(long)]
        growth: Option<f64>,
        /// Monthly churn, per cent.
        #[arg(long)]
        churn: Option<f64>,
        /// The share of new subscribers prepaying a year, per cent.
        #[arg(long)]
        yearly: Option<f64>,
        /// The share of the quota in use, per cent: stored bytes, what the quota counts (D28).
        #[arg(long)]
        fill: Option<f64>,
        /// The country mix's VAT, per cent.
        #[arg(long)]
        vat: Option<f64>,
    },
    /// Book the payment events the token server has not posted yet.
    Post {
        #[arg(long)]
        dry_run: bool,
    },
    /// Record a filing as done, with its figures (ustva | oss | zm | ust_annual | kst | gewst |
    /// ebilanz | statements | adoption | deposit | transparency).
    Filed {
        kind: String,
        period: String,
        /// The BZSt's reference number, the ELSTER transfer ticket.
        #[arg(long)]
        reference: Option<String>,
        /// The day it was paid (YYYY-MM-DD).
        #[arg(long)]
        paid: Option<String>,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        input_vat: Option<String>,
        #[arg(long)]
        special_prepayment: Option<String>,
        /// The UStVA replaces the one recorded for the period (Kz 10): a new row that is then the
        /// return in effect. A period recorded already is otherwise not recorded again; its
        /// payment day, reference or note are added to its row.
        #[arg(long)]
        corrected: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// The tax settings: the OSS registration's first day, Ist or Soll, countries sold or blocked.
    Settings {
        #[arg(long)]
        oss_since: Option<String>,
        /// ist | soll
        #[arg(long)]
        taxation: Option<String>,
        /// A country outside the EU to sell to (repeatable).
        #[arg(long)]
        sell: Vec<String>,
        /// A country outside the EU to block at checkout (repeatable).
        #[arg(long)]
        block: Vec<String>,
        /// Registered in a jurisdiction outside the EU: `CC:rate` per mille (GB:200), its VAT
        /// charged at checkout from now on; `CC:0` ends it (repeatable).
        #[arg(long)]
        register: Vec<String>,
        /// The tax office allowed a currency without an official rate to be declared at the
        /// euros its provider settled (§ 16 (6) S. 3 UStG): `ARS=<the office's letter: office,
        /// date, reference>`; from then on checkouts may charge it. `ARS=` withdraws it (repeatable).
        #[arg(long)]
        settlement_rate: Vec<String>,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum AuthorityCmd {
    /// The open requests, deadline first (overdue marked); `--all` the answered ones too.
    List {
        #[arg(long)]
        all: bool,
    },
    /// A request and, for every id of its scope, what we hold: what can be handed over.
    Show { id: i64 },
    /// Record a request received by letter, fax or mail.
    Add {
        /// Who asks, e.g. "LKA Berlin".
        #[arg(long)]
        authority: String,
        /// The legal basis it names, e.g. "§ 100j StPO".
        #[arg(long)]
        legal_basis: String,
        /// The ids it asks about: drives (d_...), buckets (d-...), public links.
        #[arg(long)]
        scope: String,
        /// YYYY-MM-DD (the end of that day, UTC).
        #[arg(long)]
        deadline: Option<String>,
        /// The customer must not be told.
        #[arg(long)]
        gag_order: bool,
        #[arg(long)]
        notes: Option<String>,
        /// When it arrived, YYYY-MM-DD (default: now).
        #[arg(long)]
        received: Option<String>,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Record the decision and what was handed over; asks first.
    Respond {
        id: i64,
        /// complied | partially complied | refused | objected.
        #[arg(long)]
        decision: String,
        /// What was handed over ("nothing" when nothing was).
        #[arg(long)]
        provided: String,
        #[arg(long)]
        notes: Option<String>,
        /// Show the plan; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum ConfigCmd {
    Show,
    Set { key: String, value: String },
}

#[derive(Subcommand, Debug)]
pub enum SchemaCmd {
    Apply,
}

#[derive(Subcommand, Debug)]
pub enum DbCmd {
    /// Try every stored token on every database it must NOT open, and say ONE line: `ALL GOOD`, `STOP: <token> opened <database>` or `NOT SPLIT`.
    CheckScope,
    /// Make the databases the environment lacks, apply each its schema, check every token and probe the group: ONE verdict line and the GROUP-REVOKE line.
    Setup,
    /// The tokens that open the databases.
    Token {
        #[command(subcommand)]
        cmd: DbTokenCmd,
    },
    /// Give a database an address of its own. The rows are copied first, and the old tables go when every server has said that it uses the new address. Run it again until it is done.
    Move {
        #[command(flatten)]
        args: dbmove::MoveDatabase,
    },
}

#[derive(Subcommand, Debug)]
pub enum DbTokenCmd {
    /// New tokens of the databases for every server, sealed to it, in a list that the map key signs. With --stolen the old tokens end at once, those of azctl, the payments service and the watcher too.
    Rotate {
        #[command(flatten)]
        args: dbmove::RotateTokens,
    },
}

#[derive(Subcommand, Debug)]
pub enum SiteCmd {
    /// Register a site: a provider's location or our own rack, with the image its servers boot.
    Create {
        #[arg(long)]
        name: String,
        /// The provider of the site's servers (`azctl providers list`), or own for our own rack.
        #[arg(long)]
        provider: String,
        #[arg(long)]
        location: Option<String>,
        /// The hardware profile of the servers at this site: a checked-in profile, registered
        /// in the control database (`azctl profile register`).
        #[arg(long, value_parser = profiles::slug_parser())]
        profile: String,
        /// Placement preference for new buckets (0 = never).
        #[arg(long, default_value_t = 100)]
        weight: i64,
        #[arg(long)]
        notes: Option<String>,
    },
    List,
    /// Sites, their nodes, blocks, buckets and fill, pending moves, and where new buckets go.
    Status,
    Set {
        name: String,
        #[arg(long)]
        weight: Option<i64>,
        #[arg(long, value_parser = profiles::slug_parser())]
        profile: Option<String>,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        location: Option<String>,
        #[arg(long)]
        notes: Option<String>,
    },
    /// "We now prefer these servers": this site gets --weight, every other site at most --others.
    Prefer {
        name: String,
        #[arg(long, default_value_t = 200)]
        weight: i64,
        #[arg(long, default_value_t = 50)]
        others: i64,
    },
    /// Plans a site's drain, changing nothing; --move marks the site draining (no new buckets) and moves its buckets to the best other block, --finish deletes the old copies. --dry-run plans whatever else is given.
    Drain {
        name: String,
        #[arg(long = "move")]
        do_move: bool,
        #[arg(long)]
        finish: bool,
        #[arg(long)]
        dry_run: bool,
    },
    Undrain {
        name: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum DiskCmd {
    /// The node's disks: fill, failed, evacuating, evacuations and the last rebalance.
    Status { node: String },
    /// Every data disk as its node sees it (signed rows in Turso): burn-in progress, SMART, the
    /// monitoring verdict, drain progress, "safe to remove: <slot>, serial <serial>", and the
    /// next command for each.
    Life { node: Option<String> },
    /// Burn a disk in: 3 to 4 days of writes, reads and self-tests before it may take data. It
    /// overwrites the disk's free space: confirm by typing its serial (`--confirm`).
    Burnin {
        node: String,
        /// The disk's label, tag, serial or kernel name.
        disk: String,
        /// The disk's serial (or tag), typed: the confirmation of the wipe.
        #[arg(long)]
        confirm: Option<String>,
        /// The disk is blank (a new disk without a file system): the node formats it as its next
        /// data disk first.
        #[arg(long)]
        format: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Stop a disk's burn-in (it stays untested).
    BurninAbort {
        node: String,
        disk: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Move every piece off a disk so it can be pulled (progress in `disk status`).
    Evacuate {
        node: String,
        disk: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Spread the pieces over the disks evenly (after adding a disk).
    Rebalance {
        node: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Pick up disks that appeared since boot (`azlin-data*` labels; init mounts them).
    Rescan { node: String },
    /// Add a disk to a server of the map draft by its tag (`New`; burn-in follows). `server
    /// confirm` adds the reported disks itself; this is for a disk added by hand.
    Add {
        server: u32,
        #[arg(long)]
        tag: String,
        #[arg(long)]
        capacity_gb: u32,
        #[arg(long, default_value_t = 1000)]
        weight_milli: u32,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Set a map disk's state in the draft: new, burn-in, in, draining, out (`in` needs a passed
    /// burn-in, checked by `map plan`).
    State {
        disk: u32,
        state: String,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Set a map disk's weight in the draft (1000 = its full share for its capacity).
    Weight {
        disk: u32,
        weight_milli: u32,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Replace the disk with this serial: it drains (`--dead`: out at once) and the new disk in
    /// the server's newest report is enrolled (admission, then burn-in).
    Replace {
        serial: String,
        #[arg(long)]
        dead: bool,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Take a map disk out of service and rewrite its volumes (fragmentation cleanup): its groups
    /// are read via parity and written to substitutes meanwhile; refused unless every group is
    /// whole. `--abort` brings it back at once.
    Compact {
        disk: u32,
        #[arg(long)]
        abort: bool,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum RepairCmd {
    /// Run a repair pass now; the disk's or the group's work first.
    Now {
        #[arg(long)]
        disk: Option<u32>,
        #[arg(long)]
        pg: Option<u32>,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// Pause repair on every server (survey, scrub and health go on); it ends by itself.
    Pause {
        /// How long, e.g. 30m, 4h (at most 7 days).
        #[arg(long = "for", default_value = "24h")]
        for_: String,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    Resume {
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// The backlog by priority, bytes left, rate and ETA, per server and together.
    Status {
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum ScrubCmd {
    /// Start the disk's light round again, or (`--deep`) a deep run.
    Start {
        #[arg(long)]
        disk: u32,
        #[arg(long)]
        deep: bool,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum MapCmd {
    /// The published epoch, the draft and the servers with their disks by state.
    Show {
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// The azlin:// line with which a new device finds the storage, and the TXT records for a name.
    Address {
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        /// Compare the TXT records at this name with the map.
        #[arg(long)]
        dns: Option<String>,
        /// Show the first line as a QR code too.
        #[arg(long)]
        qr: bool,
    },
    /// Start a draft (on top of the published epoch, or the first epoch with `--rule`).
    Init {
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[arg(long, default_value = "one-server")]
        rule: String,
    },
    /// Set the draft's rule: one-server, three-servers, three-dcs-one-server,
    /// three-dcs-two-servers, three-dcs, many-dcs.
    Rule {
        name: String,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// Set the name of the operator in the draft. Whoever reads the map sees it.
    Operator {
        name: String,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// Set how somebody gets an account: `paid`, `invited`, or `free` with a size, e.g. `azctl map sign-up free --size 5GB`.
    SignUp {
        #[command(flatten)]
        args: map::SignUpArgs,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// Set where somebody pays: the name of the site, e.g. `azctl map pay-at pay.example.com`, or `nobody`.
    PayAt {
        #[command(flatten)]
        args: map::PayAtArgs,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// Set whom the servers ask for the time: `program` is the list that comes with the release, `these` takes a file with your own.
    TimeServers {
        #[command(flatten)]
        args: map::TimeServersArgs,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// The key that the first server made for the metadata group. It certifies the keys that sign in every device.
    GroupKey {
        #[command(subcommand)]
        cmd: map::GroupKeyCmd,
    },
    /// The key that signs what somebody has paid for.
    PaymentsKey {
        #[command(subcommand)]
        cmd: map::PaymentsKeyCmd,
    },
    /// Set how many servers vote in the metadata group: 1, 3 or 5. Three vote by themselves as soon as three servers may; five
    /// only by this command.
    Voters {
        count: u8,
        /// Only these servers may vote, e.g. 1,2,3 (default: every server).
        #[arg(long, value_delimiter = ',')]
        among: Vec<u32>,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// Add a datacenter to the draft.
    DcAdd {
        name: String,
        #[arg(long, default_value = "")]
        metro: String,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// The dry run of the draft: the moves, the bytes and the time, what the layout survives,
    /// the burn-in gate.
    Plan {
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        /// The link speed to estimate with, Mbit/s (default: 10 Gbit/s at 80 %).
        #[arg(long)]
        link_mbps: Option<u64>,
    },
    /// Sign the draft with the map key and publish it into cluster_maps.
    Apply {
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[arg(long)]
        link_mbps: Option<u64>,
        #[arg(long)]
        dry_run: bool,
        /// The dev environment's process-mode disks have no burn-in: skip the gate there.
        #[arg(long)]
        dev_skip_burnin: bool,
        /// The `draft_hash` of the plan that was confirmed: another draft is refused.
        #[arg(long)]
        draft_hash: Option<String>,
    },
    /// Two signed maps have one number: say with the root key which one counts. Until then the servers save nothing new.
    Settle {
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        /// The beginning of the hash of the newest map that is right (without it the command lists the maps)
        #[arg(long, value_name = "HASH")]
        counts: Option<String>,
        #[command(flatten)]
        root: map::RootArgs,
        /// Replace the map key as well, which has signed both maps
        #[arg(long)]
        new_key: bool,
        /// Go on although files that were saved under the other map can become unreadable
        #[arg(long)]
        lose_files: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Take the rows above the newest map away that are no maps. A copy of each stays on this computer.
    DropRows {
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// How far the newest epoch has spread over the nodes.
    Progress {
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// The draft file: `--discard` throws it away.
    Draft {
        #[arg(long)]
        discard: bool,
    },
    /// The operator's map key and the root key that vouches for it: init, show (the root for node.toml), rotate.
    Key {
        #[command(subcommand)]
        cmd: MapKeyCmd,
    },
}

#[derive(Subcommand, Debug)]
pub enum OperatorCardCmd {
    /// The published card: its name, its number, the fingerprint to tell customers, its link
    Show {
        /// Write the card into this file
        #[arg(long)]
        out: Option<std::path::PathBuf>,
    },
    /// Signs a card and publishes it at the token server. A later one replaces it: customers keep their drives
    Publish {
        /// The name customers see
        #[arg(long)]
        name: String,
        /// The address of the token server, https://token.example.com (dev: the local one)
        #[arg(long)]
        token_server: Option<String>,
        /// A host of the storage, or .example.com for every name below it; more than once for several
        #[arg(long = "host")]
        hosts: Vec<String>,
        /// How customers reach you
        #[arg(long, default_value = "")]
        contact: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum MapKeyCmd {
    /// The root key of a new cluster in a file of its own, sealed with a passphrase, and the first map key in this keychain. The map key
    /// signs for this one cluster.
    Init {
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[command(flatten)]
        root: map::RootArgs,
    },
    /// The current key's generation and the name of the root key (`[map] root` in node.toml).
    Show,
    /// The next map key, for which the root key vouches. It signs the map of every cluster and every price list again.
    Rotate {
        #[command(flatten)]
        root: map::RootArgs,
        #[arg(long)]
        dry_run: bool,
        /// The `plan_hash` of the plan that you have read: what it shows as not signed on this computer is right
        #[arg(long, conflicts_with = "leave_unread")]
        plan_hash: Option<String>,
        /// Do not sign what was not signed on this computer. It ends with the old key
        #[arg(long)]
        leave_unread: bool,
        /// Somebody else has the old key, or may have it: it ends at once, and not after a day
        #[arg(long)]
        stolen: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum ProfileCmd {
    /// The checked-in profiles beside their rows in the control database and the servers that
    /// name them.
    List,
    /// Put checked-in profiles into the control database (all of them without a slug). A draft
    /// stays unconfirmed; a confirmed profile is never registered again with other devices.
    Register {
        #[arg(value_parser = profiles::slug_parser())]
        slug: Vec<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// A profile file from the output of iso/kernel/probes/capture.sh, for review and merge.
    Capture {
        /// The capture script's output.
        file: std::path::PathBuf,
        /// The new profile's slug (<model>-<arch>[-<cpu>]-<storage>).
        #[arg(long)]
        slug: String,
        /// Where the profile file goes (default: stdout).
        #[arg(long)]
        out: Option<std::path::PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ServerCmd {
    /// Register a new server: node.toml, the IPMI login in the secrets repo, the provider details
    /// and costs sealed, the map draft, the boot instructions.
    Add {
        #[arg(long)]
        name: String,
        /// The datacenter in the map (a new one is added).
        #[arg(long)]
        dc: String,
        #[arg(long, default_value = "")]
        metro: String,
        /// The server's provider (its name in `azctl providers list`); empty: not recorded.
        #[arg(long, default_value = "")]
        provider: String,
        #[arg(long, default_value = "")]
        provider_ref: String,
        #[arg(long, default_value = "")]
        site: String,
        /// The server's hardware profile: a checked-in profile registered in the control
        /// database; the node's signed row names it, and it decides which image the node runs.
        #[arg(long, value_parser = profiles::slug_parser())]
        profile: String,
        #[arg(long)]
        public_ip: Vec<String>,
        #[arg(long)]
        private_ip: Vec<String>,
        #[arg(long, default_value = "")]
        ipmi_addr: String,
        #[arg(long)]
        ipmi_user: Option<String>,
        /// `-` reads it from stdin; else AZLIN_IPMI_PASSWORD (what AzCtl sets).
        #[arg(long)]
        ipmi_password: Option<azlin_proto::Secret<String>>,
        #[arg(long, default_value_t = 10)]
        link_gbit: u32,
        #[arg(long, default_value = "")]
        notes: String,
        #[arg(long)]
        block: Option<String>,
        #[arg(long)]
        slot: Option<u32>,
        /// virtual-media or rescue.
        #[arg(long, default_value = "virtual-media")]
        boot: String,
        /// Where node.toml and boot.txt go (default: <config>/<env>/servers/<name>).
        #[arg(long)]
        out: Option<std::path::PathBuf>,
        /// The off-site target for node.toml's [offsite] as `backup export --offsite` takes it
        /// (AZLIN_OFFSITE_USER / AZLIN_OFFSITE_PASSWORD over the secrets repo's). Without it the
        /// secrets repo's `<env>/offsite.url`, `.user`, `.password` are taken, and required.
        #[arg(long = "offsite", conflicts_with = "no_offsite")]
        offsite: bool,
        /// Purchase price, e.g. 2499.00 (in --currency).
        #[arg(long)]
        price: Option<String>,
        #[arg(long, default_value = "EUR")]
        currency: String,
        /// YYYY-MM-DD.
        #[arg(long)]
        purchase_date: Option<String>,
        #[arg(long, default_value = "")]
        invoice: String,
        #[arg(long, default_value = "")]
        supplier: String,
        /// Monthly rent of a rented server, e.g. 514.00.
        #[arg(long)]
        rent: Option<String>,
        #[arg(long, default_value = "")]
        contract_terms: String,
        /// straight-line, immediate or none.
        #[arg(long, default_value = "none")]
        depreciation: String,
        #[arg(long)]
        life_months: Option<u32>,
        /// reverse-charge, domestic-19, domestic-7, none.
        #[arg(long, default_value = "reverse-charge")]
        vat: String,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        /// Write no [offsite] into node.toml (a node that keeps no off-site copy). Without it the
        /// secrets repo's <env>/offsite.url, .user and .password are required.
        #[arg(long)]
        no_offsite: bool,
        /// Take over this lost node's block and slot (any provider): it is fenced first, the new
        /// node is registered in its place, and its data comes back from the off-site copy or
        /// the peers. Keep its --name to keep its endpoint.
        #[arg(long, value_name = "NODE", conflicts_with_all = ["block", "slot"])]
        replace: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// A server's hardware report and its configuration check (waiting until it reported).
    Status {
        server: u32,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// Put the server's admitted disks into the draft, straight into burn-in.
    Confirm {
        server: u32,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Every disk of the server drains: its shards move away while it still serves reads.
    Drain {
        server: u32,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// The server's disks go out (after a published drain; `--force` for a dead server).
    Remove {
        server: u32,
        #[arg(long)]
        force: bool,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Every server of the draft: disks by state, the last report.
    List {
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// A node that is registered already (a running fleet, the dev stack) joins the map draft;
    /// `server confirm` then takes its disks.
    Adopt {
        server: u32,
        #[arg(long)]
        dc: String,
        #[arg(long, default_value = "")]
        metro: String,
        #[arg(long, default_value = map::DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// One server gets the new lists of the databases by hand, and the others ask it for them:
    /// after `db token rotate --stolen ctl` no server can read them in the control database.
    Papers(server_orders::papers::PapersArgs),
}

#[derive(Subcommand, Debug)]
pub enum BlockCmd {
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        endpoint: String,
        #[arg(long, default_value = "2+1")]
        layout: String,
        #[arg(long, default_value = "local")]
        backend: String,
    },
    List,
    /// Where a block's pieces live (every block's when none is named): the datacenter of each
    /// slot, the pieces per datacenter, and whether the block survives the loss of one datacenter
    /// (production: 4+2 over 3, 2 each).
    Placement {
        block: Option<String>,
    },
    /// Seal the block secrets for the current and the next epoch (run monthly, or by cron).
    SecretRotate {
        #[arg(long)]
        block: String,
    },
    /// A new box key for the block (M11; every fence does it): sealed to each of its nodes, and
    /// everything sealed to the old key sealed again to it, so a fenced node's copy of the old
    /// key opens nothing new.
    Rekey {
        block: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// The remote-s3 backend of an overflow block (§7.10): endpoint, bucket and keys (secret sealed).
    RemoteSet {
        #[arg(long)]
        block: String,
        #[arg(long)]
        endpoint: String,
        #[arg(long)]
        bucket: String,
        #[arg(long)]
        access_key: String,
        /// The secret key, or `-` to read it from stdin (keeps it off the command line).
        #[arg(long)]
        secret_key: azlin_proto::Secret<String>,
    },
    /// Order servers at a provider that sells them through its API (§7.9): lists matching
    /// products, asks, orders.
    Order {
        /// The provider (default: the environment's only one that orders servers).
        #[arg(long)]
        provider: Option<String>,
        /// The provider's server type (its product, e.g. what `block order --dry-run` lists).
        #[arg(long = "type")]
        server_type: String,
        #[arg(long, value_delimiter = ',')]
        locations: Vec<String>,
        #[arg(long, default_value_t = 3)]
        count: u32,
        #[arg(long)]
        uplink_10g: bool,
        #[arg(long)]
        ssh_key: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum NodeCmd {
    /// What a node reported to Turso without ssh (REVIEW-INIT I6): its log lines (the kernel's,
    /// init's, s3d's), the newest boot's; with --boot its boots (phase, release, slot, upgrade, last
    /// error).
    Logs {
        /// A node name (n1) or id.
        node: String,
        /// The node's boots instead of its lines.
        #[arg(long)]
        boot: bool,
        /// Keep printing new lines (JSON lines under --json), following the node across reboots.
        #[arg(long)]
        follow: bool,
        /// Only lines of the last <since>: `30m`, `24h`, `7d` or plain seconds.
        #[arg(long, value_parser = duration_secs)]
        since: Option<i64>,
        /// Only lines at this level or worse: error, warn, info, debug.
        #[arg(long)]
        level: Option<String>,
        /// At most this many lines (the newest), or boots.
        #[arg(long, default_value_t = 500)]
        limit: usize,
    },
    /// The nodes' Turso tokens (§4.9): `node token renew` mints the next one at Turso's Platform API
    /// for every node within 4 days of its end (the token server's upkeep does it hourly).
    Token {
        #[command(subcommand)]
        cmd: NodeTokenCmd,
    },
    /// Provision a provider's server into a block slot: node add, rescue, reset, the script, /health.
    Provision {
        /// The provider's id of the server; with --create, the name of the virtual server to create.
        server: String,
        /// The server's provider (default: the environment's only server provider).
        #[arg(long)]
        provider: Option<String>,
        /// Create a virtual server of this type at the provider instead of using a server it has.
        #[arg(long)]
        create: Option<String>,
        /// Where --create puts it (default: the provider's `location`).
        #[arg(long)]
        location: Option<String>,
        #[arg(long)]
        block: String,
        #[arg(long)]
        slot: u32,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        ip: Option<String>,
        #[arg(long)]
        ipv6: Option<String>,
        #[arg(long)]
        data_disk: Vec<String>,
        #[arg(long)]
        ssh_key: Option<String>,
        /// The rescue system's SSH host key fingerprint (SHA256:...) as the provider's console shows it, when its API names none: node.toml goes only to a rescue system that shows it.
        #[arg(long)]
        host_key: Option<String>,
        /// The site the server stands at (its profile is the default).
        #[arg(long)]
        site: Option<String>,
        /// The server's hardware profile (default: the site's or the node's): the active image of
        /// its arch is written. A Cloud server's, or a server without a site, is named here.
        #[arg(long, value_parser = profiles::slug_parser())]
        profile: Option<String>,
        /// The disk the image goes to (required for a dedicated server: `lsblk` in the rescue system;
        /// /dev/disk/by-id/... is stable). A Cloud server's is /dev/sda.
        #[arg(long)]
        boot_disk: Option<String>,
        /// The boot disk holds only the image (default on a dedicated server: the rest of it is azlin-data0).
        #[arg(long)]
        no_boot_disk_data: bool,
        /// The server's SSD for the metadata group (formatted azlin-meta, node.toml [meta]; the Raft
        /// log mirrored on azlin-data0). Without it the metadata stays on the data disks, mirrored.
        #[arg(long)]
        meta_disk: Option<String>,
        /// Plain HTTP on :9000 until the block's certificate is loaded (before `azctl cert issue`).
        #[arg(long)]
        plain_http: bool,
        /// Write no [offsite] into node.toml (a node that keeps no off-site copy). Without it the
        /// secrets repo's <env>/offsite.url, .user and .password are required.
        #[arg(long)]
        no_offsite: bool,
        /// The server held an azlin node before: format its disks that carry a node's label too.
        /// Without it the script stops, before it writes, at a disk that carries one (it is another
        /// node's unless that node is gone).
        #[arg(long)]
        wipe_labelled: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Move a node to another server keeping its identity (§7.14); --keep-data keeps the moved disks' contents.
    Move {
        node: String,
        /// The provider's id of the new server; with --create, the name of the virtual server to create.
        new_server: String,
        /// The new server's provider (default: the environment's only server provider).
        #[arg(long)]
        provider: Option<String>,
        /// Create a virtual server of this type at the provider.
        #[arg(long)]
        create: Option<String>,
        /// Where --create puts it (default: the provider's `location`).
        #[arg(long)]
        location: Option<String>,
        #[arg(long)]
        site: Option<String>,
        #[arg(long, value_parser = profiles::slug_parser())]
        profile: Option<String>,
        #[arg(long)]
        ip: Option<String>,
        #[arg(long)]
        ipv6: Option<String>,
        #[arg(long)]
        data_disk: Vec<String>,
        /// The new server's boot disk (required for a dedicated server, as for `node provision`).
        #[arg(long)]
        boot_disk: Option<String>,
        /// The boot disk holds only the image (default on a dedicated server: the rest of it is azlin-data0).
        #[arg(long)]
        no_boot_disk_data: bool,
        /// The new server's metadata SSD (required when the node's node.toml names [meta] dir).
        #[arg(long)]
        meta_disk: Option<String>,
        /// The data disks were moved or copied (labels azlin-data*): no mkfs, the node catches up from the log.
        #[arg(long)]
        keep_data: bool,
        /// The new server held an azlin node before: format its disks that carry a node's label too
        /// (as for `node provision`). The node's own server needs no flag.
        #[arg(long, conflicts_with = "keep_data")]
        wipe_labelled: bool,
        #[arg(long)]
        ssh_key: Option<String>,
        /// The new server's rescue system's SSH host key fingerprint (SHA256:...) as the provider's console shows it, as for `node provision`.
        #[arg(long)]
        host_key: Option<String>,
        #[arg(long)]
        cancel_old: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Record which site a node stands at, which image it boots and which datacenter (building) it
    /// stands in (as the provider names the building; the failure domain of `block placement`).
    SetSite {
        node: String,
        #[arg(long)]
        site: Option<String>,
        #[arg(long, value_parser = profiles::slug_parser())]
        profile: Option<String>,
        #[arg(long)]
        datacenter: Option<String>,
    },
    /// Every node's datacenter from the server providers' lists, by IPv4.
    SyncDatacenters {
        #[arg(long)]
        dry_run: bool,
    },
    /// The rows of servers and clusters in the control database that azctl leaves out, because somebody
    /// else wrote them or put them back; and the servers and clusters whose rows are gone.
    Strangers {
        /// Delete the rows that somebody else wrote. No server is cancelled or erased.
        #[arg(long, conflicts_with = "take_back")]
        remove: bool,
        /// Take the rows as they are now: for a control database that you set back yourself.
        #[arg(long)]
        take_back: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// A reset at the node's provider, by node name (software, `--hard` for hardware).
    Reset {
        node: String,
        #[arg(long)]
        hard: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Boot a node into the rescue system for manual work.
    Rescue {
        node: String,
        #[arg(long)]
        ssh_key: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Provision a new server into a dead node's slot and change the membership.
    Replace {
        old: String,
        new_server: String,
        /// The new server's provider (default: the environment's only server provider).
        #[arg(long)]
        provider: Option<String>,
        /// The new server's boot disk (`node provision --boot-disk`).
        #[arg(long)]
        boot_disk: Option<String>,
        /// The new server's data disks, once per disk (`node provision --data-disk`; a dedicated
        /// server has no default).
        #[arg(long)]
        data_disk: Vec<String>,
        /// The new server's metadata SSD (`node provision --meta-disk`). Without it the metadata
        /// stays on the data disks, mirrored.
        #[arg(long)]
        meta_disk: Option<String>,
        /// The new server held an azlin node before: format its disks that carry a node's label too
        /// (as for `node provision`). The old node's own server needs no flag.
        #[arg(long)]
        wipe_labelled: bool,
        #[arg(long)]
        cancel_old: bool,
        #[arg(long)]
        dry_run: bool,
    },
    Add {
        #[arg(long)]
        block: String,
        #[arg(long)]
        slot: u32,
        #[arg(long)]
        name: String,
        #[arg(long)]
        cluster_addr: String,
        #[arg(long)]
        public_url: String,
        #[arg(long)]
        ipv4: Option<String>,
        #[arg(long)]
        ipv6: Option<String>,
        /// Where to write node.toml (default: ./node-<name>.toml).
        #[arg(long)]
        out: Option<String>,
        /// Dev builds only: control URL override written into node.toml.
        #[arg(long)]
        control_url: Option<String>,
        #[arg(long)]
        data_dir: Vec<String>,
        /// A Turso token for the node (Turso Cloud), or `-` to read it from stdin; local sqld
        /// tokens are minted by ctl.
        #[arg(long)]
        token: Option<azlin_proto::Secret<String>>,
        #[arg(long)]
        site: Option<String>,
        #[arg(long, value_parser = profiles::slug_parser())]
        profile: Option<String>,
    },
    List,
}

#[derive(Subcommand, Debug)]
pub enum BucketCmd {
    /// Move a bucket to another block (§7.10): copy, switch, redirect; `--finish` deletes the old copy after 7 days or the bucket's version retention, if longer (`--yes`: earlier). Refused between two blocks of one cluster, and for a bucket with long-lived access keys.
    Move {
        name: String,
        #[arg(long)]
        to: String,
        #[arg(long)]
        finish: bool,
        /// The plan: what would be copied and switched (or deleted with --finish), and what the
        /// run would refuse; nothing is changed.
        #[arg(long)]
        dry_run: bool,
    },
    /// Finish a bucket move whose sweep is pending (`bucket list` names it; the watcher pages
    /// move-sweep-pending; AzCtl: Buckets, Finish move): runs the sweep that brings the old
    /// block's late writes and deletes over, once every node of both clusters reads its entries.
    Sweep {
        name: String,
    },
    Create {
        #[arg(long)]
        name: String,
        /// The block; without it the placement rule picks one (most free space, site weights, no draining site).
        #[arg(long)]
        block: Option<String>,
        #[arg(long, default_value = "100GB")]
        quota: String,
        #[arg(long)]
        canary: bool,
        #[arg(long, default_value = "14", value_parser = days_arg)]
        retention_days: azlin_proto::units::Days,
    },
    List {
        #[arg(long)]
        block: Option<String>,
    },
    Set {
        name: String,
        #[arg(long)]
        read_only: Option<bool>,
        #[arg(long)]
        canary: Option<bool>,
        #[arg(long)]
        quota: Option<String>,
        #[arg(long, value_parser = days_arg)]
        retention_days: Option<azlin_proto::units::Days>,
    },
    Delete {
        name: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum KeyCmd {
    Create {
        #[arg(long)]
        bucket: String,
        /// `rw`, `ro`, or `wo`: adds new objects and does nothing else, for a server that makes
        /// backups.
        #[arg(long, default_value = "rw")]
        perms: String,
        /// The folder the key is held to, such as `backups/web1/`. Default: the whole bucket, for
        /// `wo` the folder `backups/`.
        #[arg(long)]
        prefix: Option<String>,
        #[arg(long, default_value = "365d")]
        expires: String,
        /// Writes `drive.json` and `credentials.json` into this folder for `azdrive login` and
        /// prints no secret. A file that is there is never replaced.
        #[arg(long, value_name = "DIR")]
        backup_host: Option<std::path::PathBuf>,
    },
    Revoke {
        id: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum DevCmd {
    /// What the local settings use: every program and folder, where it was found, its version,
    /// and what the checks refuse (the CLI's settings are its variables: AZLIN_AZINIT, ...).
    Settings,
    Up {
        #[arg(long)]
        processes: bool,
        #[arg(long)]
        vms: bool,
        /// A starting shape sized for this machine: `single` (one node on the block store),
        /// `stage0` (one server whose disks the cluster map places 4+2 over), `cluster` (several
        /// servers on the cluster map); the local settings may change their numbers. It sets the
        /// nodes, the layout and the disks; one this machine's memory cannot hold is refused.
        #[arg(long)]
        preset: Option<String>,
        /// Default: 3 servers on the cluster map. With a layout of the block store: as many as it has
        /// slots.
        #[arg(long)]
        nodes: Option<u32>,
        /// Default: 4+2, the one layout of the cluster map. Another one, such as 2+1, starts the older
        /// block store.
        #[arg(long)]
        layout: Option<String>,
        #[arg(long)]
        no_token: bool,
        #[arg(long)]
        fast_raft: bool,
        /// Default: 3 on three servers of the cluster map, so that writes go on while one is down; 6 on
        /// one server, 3 on two, 2 on more than three and on the block store.
        #[arg(long)]
        disks_per_node: Option<u32>,
        /// Route cluster traffic through the fault proxy (`azctl proxy`) for partition tests.
        #[arg(long)]
        fault_proxy: bool,
        /// The last node reports this release (canary routing, D53).
        #[arg(long)]
        canary_release: Option<String>,
        /// VM mode: the VM profile (default: the one of this machine's arch).
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(vm::Target::names()))]
        profile: Option<String>,
        /// The plan: what starts on which ports (nothing starts).
        #[arg(long)]
        dry_run: bool,
    },
    Down {
        /// Delete the state dir too: the database, the nodes' data, the test drives (asks first).
        #[arg(long)]
        wipe: bool,
        #[arg(long)]
        dry_run: bool,
    },
    Status {
        /// Files and pids only, no node asked; a stopped environment answers too.
        #[arg(long)]
        quick: bool,
    },
    Logs {
        #[arg(long)]
        node: Option<String>,
        #[arg(long, default_value_t = 40)]
        lines: usize,
    },
    /// One node of the running environment: `stop` (SIGTERM; a VM loses power), `kill` (SIGKILL),
    /// `start` (with the arguments `up` gave it), `restart`; `add` (no name): one more server
    /// joins the v1 store's cluster map (stage 0) with its disks burned in, and the servers move
    /// onto it the shards the next map epoch places there (`dev rebalance` shows the moves).
    Node {
        action: String,
        name: Option<String>,
        /// `add`: the datacenter the server stands in (default: stage 0's first server's, dev1).
        #[arg(long)]
        dc: Option<String>,
    },
    /// The running environment's disks: `add` one to a node while it runs, `evacuate` one.
    Disk {
        #[command(subcommand)]
        cmd: DevDiskCmd,
    },
    /// How the data moves: per disk and per node the fill, what moved and what is left, the
    /// rate, the time to go, and the state (idle, rebalancing, evacuating). `--watch`: a look
    /// every `--every` seconds until the moves are done (with --json one document per line).
    Rebalance {
        #[arg(long)]
        watch: bool,
        #[arg(long, default_value_t = 3)]
        every: u64,
    },
    /// `node replace` here: a fresh node (in VM mode a 4th VM) takes the slot of `name` and refills
    /// it from the peers. `--keep-old`: a planned drain (the old node is drained, keeps running until
    /// the newcomer is ready, then stops); without it the old node is stopped first (a dead node).
    ReplaceNode {
        name: String,
        #[arg(long)]
        keep_old: bool,
    },
    /// One more server for the v1 store's growth, in datacenter `--dc` (a name the drills and
    /// `server adopt` use): a node with the environment's disks per node in the cluster's block
    /// at its next free slot (as `server add --block` registers a rented server), in the
    /// balancer's pool, started and its disks burned in: it answers S3 for every bucket. It joins
    /// the map, and the metadata group, when the operator takes it in: `server adopt <id> --dc
    /// <dc>`, `server confirm <id>`, `map apply`.
    AddServer {
        #[arg(long)]
        dc: String,
    },
    /// A second block next to the running one (scale-up is a new block, §7.3): `--layout 2+1`
    /// (three more nodes) or `1+0` (one; a test layout without parity, for a 4th VM).
    AddBlock {
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "2+1")]
        layout: String,
    },
    /// What a client needs: the token server, the S3 endpoint and each node, the relay, the
    /// control URL, the test drives (their secrets with --show-secrets).
    Keys {
        #[arg(long)]
        show_secrets: bool,
    },
    /// Test drives at the local token server: `drive create`, `drive delete <id>`.
    Drive {
        #[command(subcommand)]
        cmd: devenv::DriveCmd,
    },
    /// Points every Azlin app on this computer at the local environment (the shared Azlin
    /// config's endpoints; a copy of the file first).
    UseLocal {
        #[arg(long)]
        dry_run: bool,
    },
    /// Points the Azlin apps on this computer back where they were before `dev use-local`.
    UseDefault {
        #[arg(long)]
        dry_run: bool,
    },
    /// Restarts parts of the running environment with this azctl and the azinit beside it,
    /// keeping its state (the drives, the payments, the books): `token`, `sandbox`, `nodes` or
    /// `all`. How a running environment takes a rebuild; the payment sandbox starts empty.
    Restart { part: String },
    /// The whole local stack: the databases, the relay, the storage and its services, the
    /// Workers, the operator's first steps, a check that it works, AzDrive on test profiles
    /// (`up`, `down`, `wipe`, `status`, `restart <part>`, `check`, `open-azdrive`).
    Stack {
        #[command(subcommand)]
        cmd: stack::StackCmd,
    },
    /// Starts AzDrive of the azul checkout on the local environment (with its own data folder).
    OpenAzdrive {
        /// The azul checkout (else $AZUL_DIR, else the one this azctl belongs to).
        #[arg(long)]
        azul: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum DevDiskCmd {
    /// One more disk for a node while it runs: a new directory disk (processes), or a blank disk
    /// hot-plugged into its VM through the QEMU monitor (the VMs of a preset). The node picks it
    /// up and takes it in as its store does: the block store spreads the node's pieces over its
    /// disks; the v1 store burns it in (a VM's blank disk is formatted first) and the next map
    /// epoch places shards on it.
    Add {
        #[arg(long)]
        node: String,
        /// A VM's new disk: its size (default 4GiB, sparse).
        #[arg(long)]
        size: Option<String>,
        /// The plan: the bay, the directory or the image, the monitor's commands.
        #[arg(long)]
        dry_run: bool,
    },
    /// Everything off a disk: the block store's evacuation on its node, or in the v1 store the
    /// next map epoch with the disk draining (its shards are copied away while it serves reads).
    Evacuate {
        #[arg(long)]
        node: String,
        /// Its label (`azlin-data3`).
        #[arg(long)]
        disk: String,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum TestCmd {
    /// The whole purchase on the running environment through its payment sandbox: a signed
    /// ladder, a card checkout, the webhook, the sealed signup, the period tokens, a file on the
    /// new drive, a renewal, a monthly plan, a returned debit, a chargeback, a refund, the books.
    Purchase {
        /// Only the first purchase: the ladder, the card, the webhook, the period tokens and a
        /// file on the new drive (the readiness check of local/fullsim.sh).
        #[arg(long)]
        quick: bool,
    },
    /// The money flows on the running environment through its payment sandbox: declined cards
    /// and their reasons, a renewal at the locked price, the operator's refunds, a provider that
    /// hangs, a sanctioned country, and the books recomputed from the journal's own entries.
    Money,
    /// The token server's contract with AzDrive's Buy storage on the running environment: the
    /// options and tiers in the buyer's country and currency, sanctions, the country's method
    /// order behind the operator's switches, the payer's details passed through and kept nowhere.
    Contract,
    /// up, AzDrive profile, metadata-repo profile, multipart, token server, aws s3api, rclone, down.
    E2e {
        #[arg(long)]
        processes: bool,
        #[arg(long)]
        vms: bool,
        /// Run against an already running environment (no up/down).
        #[arg(long)]
        no_up: bool,
        /// Keep the environment running afterwards.
        #[arg(long)]
        keep: bool,
        /// Only these suites (azdrive, metadata, multipart, token, shares, isolation, burglar, aws,
        /// rclone, images).
        #[arg(long)]
        only: Vec<String>,
    },
    /// The fault catalogue of §16.4 under load, each scenario ending with the invariant table.
    Chaos {
        #[arg(long)]
        processes: bool,
        #[arg(long)]
        vms: bool,
        /// One scenario by name (see --list).
        #[arg(long)]
        scenario: Option<String>,
        #[arg(long)]
        list: bool,
        /// Let the nemesis pick scenarios for --minutes with --seed.
        #[arg(long)]
        random: bool,
        #[arg(long, default_value_t = 10)]
        minutes: u64,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Replay the schedule of this seed (same as --random --seed).
        #[arg(long)]
        replay: Option<u64>,
        /// The quick subset with short holds (CI).
        #[arg(long)]
        quick: bool,
        /// The v1 store's catalogue (stage 0: one server, 4+2 over 12 disks) instead of the
        /// block store's; scenarios whose features the node lacks are listed as pending.
        #[arg(long)]
        store: bool,
        #[arg(long, default_value = "2+1")]
        layout: String,
        /// VM mode without DNS (M1).
        #[arg(long)]
        no_dns: bool,
        /// Start the environment with the fault proxy (partition, latency, loss scenarios).
        #[arg(long)]
        fault_proxy: bool,
        /// Run against an already running environment (no up/down).
        #[arg(long)]
        no_up: bool,
        #[arg(long)]
        keep: bool,
    },
    /// Hours of random faults while a checker writes, reads back and verifies every acknowledged
    /// object; a JSON report with the verdict (`local/drills/` reads it).
    Soak {
        #[arg(long, default_value_t = 60)]
        minutes: u64,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Minutes per checker window (each with its own keys and CAS history).
        #[arg(long, default_value_t = 10)]
        window_minutes: u64,
        #[arg(long, default_value_t = 20)]
        faults_per_hour: u64,
        /// No chaos monkey: the load alone.
        #[arg(long)]
        no_faults: bool,
        /// More workers and small objects (the OOM drill).
        #[arg(long)]
        heavy: bool,
        /// Bytes the checker may write over the run.
        #[arg(long, default_value = "2GB")]
        budget: String,
        /// Where the JSON report goes.
        #[arg(long)]
        report: Option<std::path::PathBuf>,
        /// Run against the running environment; else a stage-0 one is started in process mode.
        #[arg(long)]
        no_up: bool,
        #[arg(long)]
        keep: bool,
    },
    /// The azul apps' own end-to-end suites (token, azcloud, azmail) against the running cluster.
    Gui {
        /// The azul checkout (else $AZUL_DIR, else the one this azctl belongs to).
        #[arg(long)]
        azul: Option<String>,
        /// Only these suites (token, azcloud, azmail).
        #[arg(long)]
        only: Vec<String>,
    },
    /// The same random operations against our cluster, s3s-fs and MinIO (§16.5).
    Differential {
        #[arg(long)]
        processes: bool,
        #[arg(long, default_value_t = 2000)]
        ops: usize,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long)]
        no_up: bool,
        /// Every reference server must start (the nightly): a run against one reference whose
        /// known differences excuse the most is no comparison (a missing one fails instead of
        /// being skipped).
        #[arg(long)]
        require_references: bool,
    },
    /// The Ceph s3-tests subset (tests/s3tests-subset.txt) with pytest against the dev cluster.
    S3tests {
        #[arg(long)]
        processes: bool,
        #[arg(long)]
        no_up: bool,
    },
    /// MinIO's warp benchmark against the running environment.
    Warp {
        #[arg(long)]
        processes: bool,
        #[arg(long, default_value = "1m")]
        duration: String,
        #[arg(long, default_value = "mixed")]
        mode: String,
        /// The baseline file: the run fails below 80% of the median of its last passing runs, and
        /// a passing run is added to it.
        #[arg(long)]
        baseline: Option<std::path::PathBuf>,
    },
    /// The overflow block (remote-s3 against s3s-fs as the object storage's stand-in) and bucket move.
    Overflow {
        #[arg(long)]
        processes: bool,
        #[arg(long)]
        no_up: bool,
    },
    /// The commands that call a provider's API, against the recorded fixtures (no live API).
    Providers {
        #[arg(long)]
        no_up: bool,
    },
    /// Every operator command against the dev environment: exit codes and a line of output each.
    Cli {
        #[arg(long)]
        no_up: bool,
    },
    /// Boot every built kernel target in QEMU to /health, check size, config, DHCP, disks, power button.
    Kernel {
        /// Profiles to boot, or `all` (default: every VM profile whose image's kernel is in out/); any
        /// checked-in profile boots its arch's image with its own consoles (t640-x86-v4-xfs12disk: COM2).
        #[arg(long)]
        profile: Vec<String>,
        #[arg(long)]
        keep: bool,
    },
    /// Real storage servers and the real client, each in a process of its own: what the client was told is
    /// there after a server was killed, also with a second one before the repair, and a wrong key gets nothing.
    #[cfg(all(feature = "dev", feature = "native-test"))]
    Native {
        /// Only this test (it may be given more than once); without it all of them.
        #[arg(long, value_enum)]
        only: Vec<testing::native_e2e::Which>,
        /// How often each test runs.
        #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u32).range(1..))]
        rounds: u32,
        /// How often a server is killed in each round.
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..))]
        kills: u32,
        /// How often in each round a second server is killed before the pieces are at home.
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..))]
        second_kills: u32,
        /// How often in each round a server or the program is killed in the middle of the sync of a folder.
        #[arg(long, default_value_t = 12, value_parser = clap::value_parser!(u32).range(1..))]
        sync_kills: u32,
        /// The program azdrive, built with the feature `test-hooks`. The four tests of signed-in devices need it.
        #[arg(long)]
        azdrive: Option<std::path::PathBuf>,
        /// The number from which the plan of the kills is made. Each round takes the next one.
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Where the run writes what it saw. The folder must not be there yet.
        #[arg(long)]
        folder: std::path::PathBuf,
    },
    /// One client of `azctl test native`. That test starts it.
    #[cfg(all(feature = "dev", feature = "native-test"))]
    NativeDevice {
        /// The file with what this client does.
        #[arg(long)]
        orders: std::path::PathBuf,
    },
    /// The deterministic simulation (turmoil): replication and the data path under seeded faults.
    #[cfg(feature = "dev")]
    Sim {
        #[arg(long, default_value_t = 20)]
        seeds: u64,
        #[arg(long, default_value_t = 1)]
        start_seed: u64,
        /// Operations per simulated client.
        #[arg(long, default_value_t = 60)]
        ops: usize,
        #[arg(long, default_value_t = 3)]
        clients: usize,
        #[arg(long, default_value = "2+1")]
        layout: String,
        #[arg(long)]
        verbose: bool,
        /// The v1 store's simulation: placement, receipts, repair and map changes under faults.
        #[arg(long)]
        store: bool,
        /// With --store: 0 one server x 12 disks, 1 three datacenters x 1 server, 2 three x 2,
        /// 3 three x 3.
        #[arg(long, default_value_t = 0)]
        stage: u8,
        /// With --store: simulated hours of faults per seed (healing time comes after).
        #[arg(long, default_value_t = 12)]
        hours: u64,
        /// With --store: objects written per seed.
        #[arg(long, default_value_t = 400)]
        writes: usize,
        /// With --store: faults per simulated hour.
        #[arg(long, default_value_t = 6)]
        faults_per_hour: u32,
    },
}

#[derive(Subcommand, Debug)]
pub enum BuildCmd {
    /// Download every pinned input into the cache (vendored crates, kernel, Limine, Zig, sqld, Debian).
    Fetch {
        /// Comma-separated input names (kernel, limine, zig, sqld, crates, image, s3s-fs, minio, warp).
        #[arg(long)]
        only: Option<String>,
        /// Also mirror the cache into the build-cache bucket.
        #[arg(long)]
        sync: bool,
    },
    /// Newer kernel of the pinned series, kernel CVEs in compiled files, other pinned inputs (§8.4).
    CheckInputs {
        #[arg(long)]
        kernel: bool,
        #[arg(long)]
        cves: bool,
        #[arg(long)]
        all: bool,
    },
    /// Download and verify a kernel release and rewrite the pin everywhere (the daily job's PR).
    BumpKernel { version: Option<String> },
}

/// `node list`: a node's row and what its heartbeat says.
#[derive(serde::Serialize)]
struct NodeListRow {
    #[serde(flatten)]
    node: signed::Signed<azlin_proto::control::Node>,
    release: Option<String>,
    ready: bool,
    reported_at: Option<i64>,
    heartbeat_age_secs: Option<i64>,
}

pub async fn main(args: Vec<String>) -> anyhow::Result<i32> {
    // `azctl ctl <command>` and `azctl <command>` are the same (any number of leading `ctl`).
    let args: Vec<String> = args.into_iter().skip_while(|a| a == "ctl").collect();
    let mut argv = vec!["azctl".to_string()];
    argv.extend(args);
    // known before the parse, so arguments that do not parse answer with a document too
    out::set_json(argv.iter().any(|a| a == "--json"));
    let matches = match Cli::command().try_get_matches_from(argv) {
        Ok(m) => m,
        Err(e) => {
            use clap::error::ErrorKind;
            let shown = matches!(
                e.kind(),
                ErrorKind::DisplayHelp
                    | ErrorKind::DisplayVersion
                    | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
            );
            if out::json() && !shown {
                out::print_error(&out::err(out::USAGE, e.to_string().trim().to_string()));
                return Ok(2);
            }
            // what clap's own `exit` would print, on the run's writers, and its exit code
            // (0 for help and version, 2 for a usage error) instead of ending the process
            let text = e.render().to_string();
            if e.use_stderr() {
                crate::ctx::err_str(&text);
            } else {
                crate::ctx::out_str(&text);
            }
            return Ok(e.exit_code());
        }
    };
    out::set_command(&command_path(&matches));
    let cli = Cli::from_arg_matches(&matches)?;
    // the one HTTP client of this run: a TLS backend that cannot start is an error here, not a
    // panic in a command later
    if let Err(e) = http::init() {
        if out::json() {
            out::print_error(&e);
            return Ok(1);
        }
        return Err(e);
    }
    out::set_json(cli.json);
    if let Some(e) = &cli.env {
        out::set_env(e);
    }
    // a dev port base out of range, or not the running environment's, is refused before a command
    // talks to a stack on the wrong ports; then the live gate of every command that changes
    // something, from the command table (RF26): the question, the audit row and the lease the
    // row names come before the arm, not from the arm that remembers them
    let ran = match dev::check_port_base() {
        Ok(()) => match command_spec::admit_cli(&matches, &cli.env, cli.yes).await {
            Ok(admitted) => {
                let ran = run(cli.cmd, cli.env, cli.yes, &admitted).await;
                // the lease the command's row names, given back whatever the run came to: done,
                // failed, or stopped at a checkpoint (ARCH29 C5b: the arm never ends it)
                admitted.end().await;
                ran
            }
            Err(e) => Err(e),
        },
        Err(e) => Err(e),
    };
    match ran {
        Ok(code) => {
            // a command that finished but not whole (`Action::degraded`) exits 1 with its document
            let code = out::exit_for(code);
            if out::json() && !out::emitted() {
                out::emit(&json!({ "exit": code }), |_| String::new())?;
            }
            Ok(code)
        }
        Err(e) if out::json() => {
            out::print_error(&e);
            // a stop that reached a checkpoint prints its document (it carries what the run did,
            // `completed` and `next`) and exits as a stopped run does (X-DELTA-STRUCT-KIT-4)
            Ok(if crate::ctx::was_cancelled(&e) {
                crate::ctx::CANCELLED
            } else if out::kind_of(&e) == out::USAGE {
                2
            } else {
                1
            })
        }
        Err(e) => Err(e),
    }
}

/// The subcommand path of a parse (`rollout status`), for the envelope.
/// A `--since` value: `30m`, `24h`, `7d`, `90s` or plain seconds.
/// A count of days from the command line: a whole number from 0 to 36525 (100 years). A larger
/// one became `days * 86_400` past i64 and wrapped (ARCH27 K8 PATTERN, K8-6).
fn days_arg(s: &str) -> Result<azlin_proto::units::Days, String> {
    s.trim()
        .parse::<i64>()
        .ok()
        .and_then(azlin_proto::units::Days::from_i64)
        .ok_or_else(|| {
            format!(
                "{s}: a number of days from 0 to {}",
                azlin_proto::units::Days::MAX.get()
            )
        })
}

/// `--as-of`: an RFC 3339 time (its offset counts) or unix seconds up to the year 9999. Unix
/// milliseconds were read as seconds, a moment 50,000 years on (ARCH27 K8 PATTERN).
fn as_of_secs(s: &str) -> Option<i64> {
    let t = s.trim();
    match t.parse::<i64>() {
        Ok(n) => (0..=253_402_300_799).contains(&n).then_some(n),
        Err(_) => azlin_proto::time::parse_iso(t),
    }
}

fn duration_secs(s: &str) -> Result<i64, String> {
    azlin_proto::time::parse_duration_secs(s)
        .map(azlin_proto::units::Secs::to_i64)
        .ok_or_else(|| format!("{s}: a duration like 30m, 24h, 7d or seconds"))
}

fn command_path(m: &clap::ArgMatches) -> String {
    let mut parts = Vec::new();
    let mut cur = m;
    while let Some((name, sub)) = cur.subcommand() {
        parts.push(name.to_string());
        cur = sub;
    }
    parts.join(" ")
}

/// A command that prints a secret for a person has no document: secrets never go into one.
fn no_secret_documents(what: &str) -> anyhow::Result<()> {
    if out::json() {
        return Err(out::err(
            out::REFUSED,
            format!("{what} prints a secret and has no --json document"),
        ));
    }
    Ok(())
}

/// A finished action whose text is one line.
fn done(action: &str, summary: impl Into<String>, result: serde_json::Value) -> Action {
    let mut a = Action::new(action, false, summary);
    a.finish(result);
    a
}

/// `secrets init`'s document. A new identity's private key is the command's answer to the person
/// who ran it, so it is the document's `result.recovery_key` (the one way a `--json` caller gets
/// it); it is never a progress line. AzCtl takes the typed answer (`api::secrets_init`) instead.
fn secrets_init_action(d: &secrets::SecretsInit) -> Action {
    let mut result = json!({ "public_key": d.public_key, "repo": d.repo });
    if let Some(k) = &d.recovery {
        result["recovery_key"] = json!(k.expose());
    }
    done(
        "secrets init",
        format!("secrets repo at {} (recipient {})", d.repo, d.public_key),
        result,
    )
}

/// The text of `secrets init` at a terminal: the summary, and a new identity's private key once,
/// as the backup to keep on paper or a USB stick (not in the repo, not on this computer).
fn secrets_init_text(a: &Action, recovery: Option<&secrets::RecoveryKey>) -> String {
    let mut t = format!("{}\n", a.summary);
    if let Some(k) = recovery {
        t.push_str(&format!(
            "\nRECOVERY KEY of the secrets (keep it on paper or a USB stick, not in the repo and not on this computer):\n\n  {}\n\n",
            k.expose()
        ));
    }
    t
}

/// After the secrets repo's recipients changed (`secrets add-recipient`, `remove-recipient`): the
/// servers are told through node_config's `backup_recipients` row, so their next daily export of
/// the control database is encrypted to the repo's set (B4-8). The repo is changed and committed
/// already; when the row cannot be written the run fails saying so, with the one command that
/// writes it, and the servers' exports stay encrypted to the old set until it runs. An
/// environment with no control database yet has no server to tell: said, not an error (a node
/// provisioned later gets the repo's recipients in its node.toml).
async fn tell_the_servers_the_recipients(cfg: &CtlConfig, env: &str) -> anyhow::Result<()> {
    let row = secrets::recipients_row(&secrets::repo(cfg, false)?)?;
    let not_told = |e: anyhow::Error| {
        let mut p = out::Progress::new();
        p.did("the repo's recipients are changed and committed");
        p.next(format!("azctl node-config backup_recipients '{row}'"));
        let why = format!("the servers were not told ({e:#}); their exports stay encrypted to the old recipients until the row is written");
        p.fail(out::err(out::FAILED, why))
    };
    let ctl = match ctl_for(cfg, env).await {
        Ok(ctl) => ctl,
        Err(e) if out::kind_of(&e) == out::NOT_CONFIGURED => {
            say!("no control database is set up for {env} yet, so no server reads the recipients: once there is one, `azctl secrets add-recipient` again - or `azctl node-config backup_recipients '{row}'` - writes the row");
            return Ok(());
        }
        Err(e) => return Err(not_told(e)),
    };
    match secrets::publish_recipients(cfg, &ctl).await {
        Ok(row) => {
            say!(
                "node_config backup_recipients: {} recipient(s); the servers' next export is encrypted to them",
                row.split(',').count()
            );
            Ok(())
        }
        Err(e) => Err(not_told(e)),
    }
}

/// The text of an action: its plan, or `line` once it ran.
/// Where a release key's passphrase comes from: one line of stdin, or the terminal.
fn passphrase_of(stdin: bool) -> relkey::Passphrase {
    if stdin {
        relkey::Passphrase::Stdin
    } else {
        relkey::Passphrase::Terminal
    }
}

/// The record of the phone `device_id` paired with this computer.
fn paired_record(device_id: &str) -> anyhow::Result<azlin_pair::DeviceRecord> {
    approvers::paired()
        .into_iter()
        .find(|p| p.record.device_id == device_id)
        .map(|p| p.record)
        .ok_or_else(|| {
            out::err(
                out::NOT_FOUND,
                format!("{device_id} is not paired with this computer (`azctl pair`, then `azctl pair list`)"),
            )
        })
}

/// The signatures the options of an approver-list change ask for: the files' lines read in.
fn cosign_of(a: CosignArgs) -> anyhow::Result<approvers::Cosign> {
    let mut lines = Vec::new();
    for f in &a.sigs {
        lines
            .push(std::fs::read_to_string(f).map_err(|e| anyhow::anyhow!("{}: {e}", f.display()))?);
    }
    let doc = match &a.doc {
        Some(f) => {
            Some(std::fs::read_to_string(f).map_err(|e| anyhow::anyhow!("{}: {e}", f.display()))?)
        }
        None => None,
    };
    Ok(approvers::Cosign {
        release: !a.no_release,
        dev: a.dev,
        pass: passphrase_of(a.passphrase_stdin),
        passphrase: None,
        lines,
        ask_phone: a.ask_phone,
        doc,
    })
}

fn paired_text(phones: &[approvers::PairedView]) -> String {
    if phones.is_empty() {
        return "no phone is paired with this computer (`azctl pair`)\n".into();
    }
    phones
        .iter()
        .map(|p| {
            format!(
                "{:<24} {:<8} {}/{}  {}  {}\n",
                p.name,
                p.platform,
                p.method,
                p.tier,
                p.device_id,
                if p.in_list {
                    "approves"
                } else {
                    "does not approve (`azctl approvers add <device id>`)"
                }
            )
        })
        .collect()
}

fn approvers_text(d: &approvers::ApproversDoc) -> String {
    let mut t = match &d.current {
        None => "no approver list yet: the first one is signed by both release keys\n".to_string(),
        Some(l) => {
            let mut t = format!("approver list {} ({}):\n", l.seq, &l.sha256[..16]);
            for a in &l.approvers {
                t.push_str(&format!(
                    "  {:<24} {}  added {}{}\n",
                    a.name,
                    a.device_id,
                    azlin_proto::time::rfc3339(a.added),
                    if a.paired { "  paired here" } else { "" }
                ));
            }
            t
        }
    };
    if let Some(p) = &d.problem {
        t.push_str(&format!("problem: {p}\n"));
    }
    t.push_str("paired with this computer:\n");
    for line in paired_text(&d.paired).lines() {
        t.push_str(&format!("  {line}\n"));
    }
    t.push_str(&format!(
        "this computer: {} ({})\n",
        d.this_name, d.this_computer
    ));
    t
}

fn approver_outcome_text(o: &approvers::ApproverOutcome) -> String {
    match o {
        approvers::ApproverOutcome::Done(c) => format!(
            "approver list {} stored and read back, signed by: {}\napprovers now: {}\n",
            c.seq,
            c.groups.join(", "),
            c.after
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        approvers::ApproverOutcome::NeedsSecondGroup {
            plan,
            groups,
            doc_file,
            sigs_file,
        } => format!(
            "approver list {} is signed by one group only ({}): nothing was stored.\n\
             Sign it on the offline machine:\n  azctl approvers sign-next {} --key <the next key's export> --out next.sig\n\
             then run this again with: --doc {} --sig {} --sig next.sig\n",
            plan.seq,
            if groups.is_empty() { "none".to_string() } else { groups.join(", ") },
            doc_file.display(),
            doc_file.display(),
            sigs_file.display()
        ),
    }
}

/// The text of an action: its plan, or what `line` makes of the run followed by the warnings it
/// raised ([`out::run_text`]; REVIEW28 C6-6).
fn action_text(a: &Action, line: impl FnOnce(&Action) -> String) -> String {
    out::run_text(a, line)
}

/// The text of `secrets rotate node-admin` / `secrets anchor` once it ran: a line per node.
fn node_admin_text(a: &Action) -> String {
    let mut t = String::new();
    for n in a.result["nodes"].as_array().into_iter().flatten() {
        let node = n["node"].as_str().unwrap_or("?");
        match n["error"].as_str() {
            Some(e) => t.push_str(&format!("{node}: NOT done: {e}\n")),
            None => t.push_str(&format!("{node}: done\n")),
        }
    }
    t
}

/// Live commands that change something ask once more (§7.13: the default environment is trial).
///
/// M13: in live the action's row goes into the audit trail before it runs (the operator, its
/// command); a trail that does not take it stops the action.
///
/// The command table asks for every command before its arm runs ([`command_spec::admit_cli`]);
/// an arm that still calls this finds the run admitted for its environment and asks nothing
/// again. The arms whose row says `Live::Arm` and the ones that guard another environment
/// (`backup restore --into-env`) are the callers that remain.
async fn live_guard(cfg: &CtlConfig, env: &str, yes: bool) -> anyhow::Result<()> {
    command_spec::guard_live(cfg, env, yes).await
}

/// The rights `key create` was asked for.
fn key_rights(perms: &str, prefix: Option<&str>) -> anyhow::Result<azlin_proto::creds::KeyRights> {
    let perms = azlin_proto::creds::Perms::parse(perms)
        .ok_or_else(|| out::err(out::USAGE, "perms rw|ro|wo"))?;
    azlin_proto::creds::KeyRights::new(perms, prefix).map_err(|why| out::err(out::USAGE, why))
}

/// Writes the files of the key just made for a backup host; a key whose files cannot be written is
/// revoked, for nobody has its secret.
async fn key_to_host(
    ctl: &Ctl,
    bucket: &azlin_proto::control::Bucket,
    block: &signed::Signed<azlin_proto::control::Block>,
    rights: &azlin_proto::creds::KeyRights,
    key: control::NewKey,
    place: &backup_host::Place,
) -> anyhow::Result<out::Action> {
    let files = place.write(&backup_host::HostKey {
        endpoint: &block.endpoint,
        bucket: &bucket.name,
        rights,
        access_key_id: &key.id,
        secret_access_key: key.secret.expose(),
        expires_at: key.expires_at,
    });
    let [link, credentials] = match files {
        Ok(files) => files,
        Err(e) => {
            ctl.key_revoke(&key.id)
                .await
                .map_err(|r| anyhow::anyhow!("{e:#}; the key {} was not revoked: {r:#}", key.id))?;
            return Err(e.context("the key was revoked again"));
        }
    };
    Ok(done(
        "key create",
        format!(
            "{} and {} written, key {} until {}",
            link.display(),
            credentials.display(),
            key.id,
            azlin_proto::time::rfc3339(key.expires_at.get())
        ),
        json!({
            "access_key_id": key.id,
            "rights": rights.text(),
            "expires_at": azlin_proto::time::rfc3339(key.expires_at.get()),
            "files": [link, credentials],
        }),
    ))
}

/// Access to a customer's bucket that `ctl` hands out itself (`creds`, `key create`, M13): asked
/// once more in live, and its audit row written before it is made (not on the local stack). In
/// live the watcher tells the operators about it (`operator-credential`, informational): an info
/// event of the control plane in the audit row's own transaction, which names only the action (the
/// bucket stays in the audit row). The watcher knows no environment, so only live writes the event.
async fn audited_grant(
    ctl: &Ctl,
    env: &str,
    yes: bool,
    action: &str,
    detail: &str,
) -> anyhow::Result<()> {
    let kind = env::Env::of(env);
    if kind.is_dev() {
        return Ok(());
    }
    if kind.is_live() && !yes {
        anyhow::ensure!(
            config::confirm(
                &format!("this is the LIVE environment: {action} {detail}; continue?"),
                false
            )?,
            "cancelled"
        );
    }
    // in live the page goes in with the audit row, one transaction (C42): no grant without both
    let page: Vec<azlin_proto::hrana::Stmt> = if kind.is_live() {
        vec![azlin_proto::stmts::node_event(
            0,
            azinit::util::now(),
            "info",
            azlin_proto::watcher::OPERATOR_CREDENTIAL_EVENT,
            action,
            1,
        )]
    } else {
        Vec::new()
    };
    ctl.audit_first_with(action, Some(detail), &page).await?;
    Ok(())
}

/// [`live_guard`], except for a plan: a dry run changes nothing and never asks.
async fn live_guard_unless(
    cfg: &CtlConfig,
    dry_run: bool,
    env: &str,
    yes: bool,
) -> anyhow::Result<()> {
    if dry_run {
        return Ok(());
    }
    live_guard(cfg, env, yes).await
}

/// Suite outcomes go to the local stack's `rollout_log` (`azctl trial report` counts them there, of
/// every environment, §7.13). The suite's own result stands whether or not its row could be
/// written, but a row that could not is said: the report would count one run fewer without a word
/// (`azctl test e2e` on a machine with no stack starts one and takes it away when it is done).
async fn record_suite(action: &str, what: &str, code: i32) {
    if let Err(e) = trial::record_suite(action, what, code).await {
        errln!("the result of {action} ({what}) is not recorded: {e:#}");
    }
}

/// The environment's control plane, the dev environment's local sqld (dev.json) or Turso, its
/// schema checked first (M51, [`schema::gate`]): the
/// same version goes on, a newer one is refused, an older one is migrated (trial, live) or
/// rebuilt (the local stack).
async fn ctl_for(cfg: &CtlConfig, env: &str) -> anyhow::Result<Ctl> {
    let ctl = if env::Env::of(env).is_dev() {
        dev::dev_ctl(&dev::load_dev()?)
    } else {
        Ctl::connect(cfg, env)?
    };
    schema::gate(&ctl).await?;
    Ok(ctl)
}

/// [`ctl_for`] for `schema apply`: a trial or live database without tables is what it sets up
/// ([`schema::gate_for_apply`]).
async fn ctl_for_apply(cfg: &CtlConfig, env: &str) -> anyhow::Result<Ctl> {
    let ctl = if env::Env::of(env).is_dev() {
        dev::dev_ctl(&dev::load_dev()?)
    } else {
        Ctl::connect(cfg, env)?
    };
    schema::gate_for_apply(&ctl).await?;
    Ok(ctl)
}

/// [`ops::Ops`] of the environment, its control database's schema checked first as
/// [`ctl_for`] checks it.
async fn ops_for(cfg: &CtlConfig, env: &str) -> anyhow::Result<ops::Ops> {
    let ops = ops::Ops::new(cfg.clone(), env.to_string())?;
    schema::gate(&ops.ctl).await?;
    Ok(ops)
}

/// The name of the environment a run acts on: `--env`, else ctl.toml's default. Checked once
/// here ([`env::Env::parse`]), and a live run with a stand-in variable from the shell refuses
/// before it does anything ([`env::live_refusal`]).
fn env_of(cfg: &CtlConfig, env: &Option<String>) -> anyhow::Result<String> {
    checked_env(env_name(cfg, env))
}

/// `name` checked as the run's own environment is ([`env_of`]): a spelling that is no environment
/// (`Live`, `prod`) is refused, and a live name with a stand-in variable set in the shell too. A
/// second environment a command names (`backup restore --into-env`) goes through here as well
/// (REVIEW28 C2-11).
fn checked_env(name: String) -> anyhow::Result<String> {
    let kind = env::Env::parse(&name).map_err(|m| out::err(out::USAGE, m))?;
    if let Some(m) = env::live_refusal(kind) {
        return Err(out::err(out::USAGE, m));
    }
    // live's secrets are not kept in a debug build's test file with its built-in passphrase (C1-11)
    keychain::backend_for(kind).map_err(|m| out::err(out::USAGE, m))?;
    Ok(name)
}

/// The environment's name as given, unchecked: for the envelope of a run that may refuse.
fn env_name(cfg: &CtlConfig, env: &Option<String>) -> String {
    env.clone().unwrap_or_else(|| cfg.env.clone())
}

/// A finding (the command ran, something is not right) exits 1 with its document.
fn finding(ok: bool) -> i32 {
    if ok {
        0
    } else {
        1
    }
}

/// What `node add` registers.
pub(crate) struct NodeAdd<'a> {
    pub block: &'a str,
    pub slot: u32,
    pub name: &'a str,
    pub cluster_addr: &'a str,
    pub public_url: &'a str,
    pub ipv4: Option<&'a str>,
    pub ipv6: Option<&'a str>,
    /// The node's Turso token (Turso Cloud): a [`Secret`](azlin_proto::Secret) (ARCH27 RF10).
    pub token: Option<azlin_proto::Secret<String>>,
    pub data_dir: Vec<String>,
    pub control_url: Option<String>,
    pub site: Option<&'a str>,
    pub profile: Option<&'a str>,
}

/// `node add`: the node registered ([`Ctl::node_add`]), its site and profile set, its node.toml
/// written to `path` - and only then its kept seed forgotten ([`Ctl::node_toml_written`]). A run
/// that fails before the write (a site or a profile that does not exist) is finished by the same
/// command again from the kept seed: the same row, the same seed in the node.toml.
pub(crate) async fn node_add_written(
    ctl: &Ctl,
    n: NodeAdd<'_>,
    path: &std::path::Path,
) -> anyhow::Result<signed::Signed<azlin_proto::control::Node>> {
    let b = ctl.block_by_name(n.block).await?;
    let key = ctl.block_key(n.block)?;
    let (node, toml) = ctl
        .node_add(
            &b,
            &key,
            n.slot,
            n.name,
            n.cluster_addr,
            n.public_url,
            n.ipv4,
            n.ipv6,
            n.token.map(|t| t.expose_owned()),
            Default::default(),
            n.data_dir,
            n.control_url,
            Default::default(),
        )
        .await?;
    if n.site.is_some() || n.profile.is_some() {
        sites::node_set_site(ctl, n.name, n.site, n.profile).await?;
    }
    config::write_node_toml(path, &toml)?;
    ctl.node_toml_written(n.name);
    Ok(node)
}

/// The arm of `cmd`. `admitted` is the command's admission: the lease its row names is held in it
/// for the whole run (`admitted.op()`, `admitted.held()`) and given back by the caller, not by the
/// arm ([`command_spec::admit_cli`]).
async fn run(
    cmd: Cmd,
    env: Option<String>,
    yes: bool,
    admitted: &command_spec::Admitted,
) -> anyhow::Result<i32> {
    let cfg = CtlConfig::load()?;
    if let Some(m) = keychain::backend_refusal() {
        return Err(out::err(out::USAGE, m));
    }
    out::set_env(&match &cmd {
        Cmd::Dev { .. } => dev::DEV_ENV.to_string(),
        _ => env_name(&cfg, &env),
    });
    match cmd {
        Cmd::Init { non_interactive } => {
            config::init_interactive(env, non_interactive).await?;
        }
        Cmd::Config { cmd } => match cmd {
            ConfigCmd::Show => {
                let e = env_of(&cfg, &env)?;
                let text = format!(
                    "{}\n# keychain: {}\n",
                    toml::to_string_pretty(&cfg)?,
                    keychain::describe()
                );
                out::emit(&config::config_doc(&cfg, &e), |_| text)?;
            }
            ConfigCmd::Set { key, value } => {
                let mut c = cfg;
                c.set(&key, &value)?;
                c.save()?;
                let a = done("config set", format!("set {key}"), json!({ "key": key }));
                out::emit(&a, |_| format!("set {key}\n"))?;
            }
        },
        Cmd::Profile { cmd } => {
            let e = env_of(&cfg, &env)?;
            match cmd {
                ProfileCmd::Capture {
                    file,
                    slug,
                    out: path,
                } => {
                    let text = std::fs::read_to_string(&file)?;
                    let profile = profiles::capture_to_profile(&text, &slug)
                        .map_err(|m| out::err(out::USAGE, m))?;
                    if let Some(p) = &path {
                        std::fs::write(p, &profile)?;
                    }
                    let shown = profile.clone();
                    out::emit(
                        &json!({ "slug": slug, "profile": profile, "written": path }),
                        |_| if path.is_some() { String::new() } else { shown },
                    )?;
                }
                ProfileCmd::List => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    let v = profiles::list(&ctl).await?;
                    out::emit(&json!({ "profiles": v }), |_| profiles::list_text(&v))?;
                }
                ProfileCmd::Register { slug, dry_run } => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    let a = profiles::register(&ctl, &slug, dry_run).await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
            }
        }
        Cmd::Schema {
            cmd: SchemaCmd::Apply,
        } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for_apply(&cfg, &e).await?;
            let n = ctl.apply_schema().await?;
            let m = ctl.apply_migrations().await?;
            let a = done(
                "schema apply",
                format!(
                    "applied {n} statements ({m} column additions) to {} ({e})",
                    ctl.url
                ),
                json!({"statements": n, "column_additions": m, "url": ctl.url}),
            );
            out::emit(&a, |a| format!("{}\n", a.summary))?;
        }
        Cmd::Db {
            cmd: DbCmd::CheckScope,
        } => {
            let e = env_of(&cfg, &env)?;
            let report = dbcheck::check(&cfg, &e, Vec::new()).await?;
            let pairs = report.pair_lines();
            for line in &pairs {
                outln!("{line}");
            }
            let a = done(
                "db check-scope",
                report.line(),
                json!({"verdict": report.line(), "good": report.good(), "pairs": pairs}),
            );
            out::emit(&a, |a| format!("{}\n", a.summary))?;
            if !report.good() {
                return Ok(1);
            }
        }
        Cmd::Db { cmd: DbCmd::Setup } => {
            let e = env_of(&cfg, &env)?;
            let mut cfg = cfg.clone();
            let outcome = dbsetup::run(&mut cfg, &e).await?;
            for line in &outcome.lines {
                outln!("{line}");
            }
            for line in outcome.check.pair_lines() {
                outln!("{line}");
            }
            let verdict = outcome.check.line();
            let group = outcome.group.line();
            let a = done(
                "db setup",
                format!("{verdict}\n{group}"),
                json!({"verdict": verdict, "good": outcome.check.good(), "group_revoke": group, "steps": outcome.lines}),
            );
            out::emit(&a, |a| format!("{}\n", a.summary))?;
            if !outcome.check.good() {
                return Ok(1);
            }
        }
        Cmd::Db {
            cmd: DbCmd::Token {
                cmd: DbTokenCmd::Rotate { args },
            },
        } => {
            let e = env_of(&cfg, &env)?;
            // not `ctl_for`, which asks the database first: after `--stolen` azctl's own token may have ended in a run that was cut off
            let ctl = Ctl::connect(&cfg, &e)?;
            let mut cfg = cfg.clone();
            let (cluster, renew) = (&args.cluster, args.renew());
            let a =
                dbmove::rotate_tokens(&mut cfg, &ctl, cluster, renew, yes, args.dry_run).await?;
            out::emit(&a, |a| action_text(a, dbmove::done_text))?;
        }
        Cmd::Db {
            cmd: DbCmd::Move { args },
        } => {
            let e = env_of(&cfg, &env)?;
            // not `ctl_for`, which refuses on a computer that does not know the address after a move: this command finds it
            let ctl = Ctl::connect(&cfg, &e)?;
            let mut cfg = cfg.clone();
            let (cluster, db) = (&args.cluster, args.database);
            let a = dbmove::move_database(&mut cfg, &ctl, cluster, db, yes, args.dry_run).await?;
            out::emit(&a, |a| action_text(a, dbmove::done_text))?;
        }
        Cmd::Block { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                BlockCmd::Create {
                    name,
                    endpoint,
                    layout,
                    backend,
                } => {
                    let (k, m) = control::parse_layout(&layout)?;
                    if env::Env::of(&e).is_live()
                        && !config::confirm(
                            &format!("create block {name} ({k}+{m}) in LIVE?"),
                            yes,
                        )?
                    {
                        return Ok(1);
                    }
                    let (b, _) = ctl.block_create(&name, &endpoint, k, m, &backend).await?;
                    // the block exists from here: a stop says so and how to seal its secrets
                    let mut p = out::Progress::new();
                    p.did(format!("created block {} (id {})", b.name, b.id));
                    p.next(format!("azctl block secret-rotate {}", b.name));
                    let master = p.check(ctl.token_master())?;
                    let sealed = ctl.block_secrets_rotate(&b, &master).await;
                    let epochs = p.check(sealed)?;
                    let a = done(
                        "block create",
                        format!(
                            "block {} id {} layout {k}+{m} endpoint {} secrets {:?}",
                            b.name, b.id, b.endpoint, epochs
                        ),
                        json!({"id": b.id, "name": b.name, "epochs": epochs}),
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                BlockCmd::List => {
                    let blocks = ctl.blocks().await?;
                    out::emit(&json!({ "blocks": blocks }), |_| {
                        let mut t = String::new();
                        for b in &blocks {
                            t.push_str(&format!(
                                "{:<6} id {:<3} {}+{} {:<10} {}\n",
                                b.name, b.id, b.k, b.m, b.backend, b.endpoint
                            ));
                        }
                        t
                    })?;
                }
                BlockCmd::Placement { block } => {
                    let blocks = match &block {
                        Some(name) => vec![ctl.block_by_name(name).await?],
                        None => ctl.blocks().await?,
                    };
                    let nodes = ctl.nodes(None).await?;
                    // the trial and dev environments run 2+1 on purpose; live must follow the rule
                    let trial = !env::Env::of(&e).is_live();
                    let placed: Vec<_> = blocks
                        .iter()
                        .map(|b| fleet::placement_doc(b, &nodes, trial))
                        .collect();
                    let text = || {
                        placed
                            .iter()
                            .map(fleet::placement_text)
                            .collect::<Vec<_>>()
                            .join("\n")
                    };
                    let warned = placed.iter().any(|d| !d.warnings.is_empty());
                    match (block, placed.first()) {
                        (Some(_), Some(doc)) => out::emit(doc, |_| text())?,
                        _ => {
                            let doc = fleet::PlacementDoc {
                                blocks: placed.clone(),
                            };
                            out::emit(&doc, |_| text())?;
                        }
                    }
                    if warned {
                        return Ok(1);
                    }
                }
                BlockCmd::SecretRotate { block } => {
                    let b = ctl.block_by_name(&block).await?;
                    let master = ctl.token_master()?;
                    let epochs = ctl.block_secrets_rotate(&b, &master).await?;
                    let a = done(
                        "block secret-rotate",
                        format!("sealed epochs {epochs:?} for {}", b.name),
                        json!({"block": b.name, "epochs": epochs}),
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                BlockCmd::Rekey { block, dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let b = ctl.block_by_name(&block).await?;
                    let mut a = Action::new(
                        "block rekey",
                        dry_run,
                        format!("A new box key for block {}", b.name),
                    );
                    a.steps = vec![
                        format!("a new X25519 key for block {}, its secret kept in this keychain", b.name),
                        "sealed to each node of the block and to each server of its cluster that held the old one (block_keys); the blocks row signed with its public half".into(),
                        "the block secrets, active long-lived keys, TLS keys and a remote-S3 secret sealed again to it, each row signed; one transaction".into(),
                    ];
                    if !dry_run {
                        // under the lease its row names, taken by the admission before this arm ran
                        let r = ctl.block_rekey_under(&b, admitted.held()?).await?;
                        let logged = ctl.log_done("ctl", "block-rekey", Some(&b.name)).await;
                        a.warnings.extend(logged);
                        a.finish(json!(r));
                    }
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                BlockCmd::RemoteSet {
                    block,
                    endpoint,
                    bucket,
                    access_key,
                    secret_key,
                } => {
                    live_guard(&cfg, &e, yes).await?;
                    let secret_key = config::secret_arg(secret_key.expose(), "--secret-key")?;
                    let b = ctl.block_by_name(&block).await?;
                    anyhow::ensure!(b.backend == "remote-s3", "{block} is not a remote-s3 block");
                    // only to a box key the keychain knows or a master signed (RCONTROL17 RC1)
                    ctl.check_sealing_key(&b).await?;
                    let sealed =
                        azlin_proto::keys::seal_to_b64(&b.box_pubkey, secret_key.as_bytes())
                            .map_err(|e| anyhow::anyhow!("seal: {e}"))?;
                    let p = format!("remote_s3:{}:", b.id);
                    let rows: Vec<(String, String)> = [
                        ("endpoint", endpoint),
                        ("bucket", bucket),
                        ("access_key", access_key),
                        ("secret_sealed", sealed),
                    ]
                    .into_iter()
                    .map(|(k, v)| (format!("{p}{k}"), v))
                    .collect();
                    ctl.node_config_set_many(&rows).await?;
                    let a = done(
                        "block remote-set",
                        format!(
                            "remote backend of {block} set (the nodes pick it up on their next poll)"
                        ),
                        json!({ "block": block }),
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                BlockCmd::Order {
                    provider,
                    server_type,
                    locations,
                    count,
                    uplink_10g,
                    ssh_key,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    let p = providers::configured::pick(
                        &cfg,
                        &e,
                        provider.as_deref(),
                        providers::Capability::Order,
                    )?;
                    let mut a = providers::block_order_plan(
                        &api,
                        &p,
                        &server_type,
                        &locations,
                        count,
                        uplink_10g,
                        dry_run,
                    )
                    .await?;
                    if !dry_run {
                        let tx = providers::block_order_tx(
                            &api,
                            &p,
                            &server_type,
                            &locations,
                            count,
                            uplink_10g,
                            ssh_key.as_deref(),
                            yes,
                        )
                        .await?;
                        let ids: Vec<String> = tx.iter().map(|(id, _)| id.clone()).collect();
                        let detail = ids.join(",");
                        if let Some(w) = ctl.log_done("ctl", "block-order", Some(&detail)).await {
                            a.warnings.push(w);
                        }
                        a.finish(json!({
                            "transactions": tx.iter().map(|(id, status)| json!({"id": id, "status": status})).collect::<Vec<_>>(),
                        }));
                    }
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!(
                                "transactions: {}\n",
                                a.result["transactions"]
                                    .as_array()
                                    .map(|t| t
                                        .iter()
                                        .filter_map(|x| x["id"].as_str())
                                        .collect::<Vec<_>>()
                                        .join(", "))
                                    .unwrap_or_default()
                            )
                        })
                    })?;
                }
            }
        }
        Cmd::Node { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                NodeCmd::Add {
                    block,
                    slot,
                    name,
                    cluster_addr,
                    public_url,
                    ipv4,
                    ipv6,
                    out: out_path,
                    control_url,
                    data_dir,
                    token,
                    site,
                    profile,
                } => {
                    let token = token
                        .map(|t| config::secret_arg(t.expose(), "--token"))
                        .transpose()?;
                    let path = out_path.unwrap_or_else(|| format!("node-{name}.toml"));
                    let node = node_add_written(
                        &ctl,
                        NodeAdd {
                            block: &block,
                            slot,
                            name: &name,
                            cluster_addr: &cluster_addr,
                            public_url: &public_url,
                            ipv4: ipv4.as_deref(),
                            ipv6: ipv6.as_deref(),
                            token: token.map(Into::into),
                            data_dir,
                            control_url,
                            site: site.as_deref(),
                            profile: profile.as_deref(),
                        },
                        std::path::Path::new(&path),
                    )
                    .await?;
                    let a = done(
                        "node add",
                        format!("node {} id {} slot {} -> {path} (keep it secret: it holds the seed and the Turso token)", node.name, node.id, node.slot),
                        json!({"id": node.id, "name": node.name, "slot": node.slot, "node_toml": path}),
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                NodeCmd::Provision {
                    server,
                    provider,
                    create,
                    location,
                    block,
                    slot,
                    name,
                    ip,
                    ipv6,
                    data_disk,
                    ssh_key,
                    host_key,
                    site,
                    profile,
                    boot_disk,
                    no_boot_disk_data,
                    meta_disk,
                    plain_http,
                    no_offsite,
                    wipe_labelled,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    // under the lease its row names, taken by the admission before this arm ran
                    let a = fleet::provision_held(
                        &cfg,
                        &e,
                        &ctl,
                        &api,
                        fleet::ProvisionOpts {
                            server,
                            provider,
                            create,
                            location,
                            block,
                            slot,
                            name,
                            ip,
                            ipv6,
                            data_disks: data_disk,
                            ssh_key,
                            host_key,
                            site,
                            profile,
                            boot_disk,
                            no_boot_disk_data,
                            meta_disk,
                            plain_http,
                            no_offsite,
                            wipe_labelled,
                            dry_run,
                            yes,
                            replacing: None,
                        },
                        admitted.op(),
                    )
                    .await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                NodeCmd::Move {
                    node,
                    new_server,
                    provider,
                    create,
                    location,
                    site,
                    profile,
                    ip,
                    ipv6,
                    data_disk,
                    boot_disk,
                    no_boot_disk_data,
                    meta_disk,
                    keep_data,
                    wipe_labelled,
                    ssh_key,
                    host_key,
                    cancel_old,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    let ops = ops_for(&cfg, &e).await?;
                    // under the lease its row names, taken by the admission before this arm ran
                    let a = sites::node_move_held(
                        &cfg,
                        &e,
                        &ops,
                        &api,
                        sites::MoveOpts {
                            node,
                            new_server,
                            provider,
                            create,
                            location,
                            site,
                            profile,
                            ip,
                            ipv6,
                            data_disks: data_disk,
                            boot_disk,
                            no_boot_disk_data,
                            meta_disk,
                            keep_data,
                            wipe_labelled,
                            ssh_key,
                            host_key,
                            cancel_old,
                            dry_run,
                            yes,
                        },
                        admitted.op(),
                    )
                    .await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                NodeCmd::SetSite {
                    node,
                    site,
                    profile,
                    datacenter,
                } => {
                    live_guard(&cfg, &e, yes).await?;
                    sites::node_set_site(&ctl, &node, site.as_deref(), profile.as_deref()).await?;
                    if let Some(dc) = &datacenter {
                        sites::node_set_datacenter(&ctl, &node, dc).await?;
                    }
                    let a = done(
                        "node set-site",
                        format!(
                            "{node}: site {} profile {} datacenter {}",
                            site.clone().unwrap_or_else(|| "(unchanged)".into()),
                            profile.clone().unwrap_or_else(|| "(unchanged)".into()),
                            datacenter.clone().unwrap_or_else(|| "(unchanged)".into())
                        ),
                        json!({"node": node, "site": site, "profile": profile, "datacenter": datacenter}),
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                NodeCmd::Strangers {
                    remove,
                    take_back,
                    dry_run,
                } => {
                    let step = match (remove, take_back) {
                        (true, _) => strangers::Step::Remove,
                        (false, true) => strangers::Step::TakeBack,
                        (false, false) => strangers::Step::List,
                    };
                    let answer = strangers::run(&ctl, step, dry_run, yes).await?;
                    out::emit(&answer, strangers::Answer::text)?;
                }
                NodeCmd::SyncDatacenters { dry_run } => {
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    let changed = fleet::sync_datacenters(&ctl, &api, dry_run).await?;
                    let doc = json!({
                        "dry_run": dry_run,
                        "changed": changed.iter().map(|(n, old, new)| json!({"node": n, "from": old, "to": new})).collect::<Vec<_>>(),
                    });
                    out::emit(&doc, |_| {
                        let mut t = String::new();
                        for (n, old, new) in &changed {
                            t.push_str(&format!(
                                "{}{n}: datacenter {} -> {}\n",
                                if dry_run { "[dry-run] " } else { "" },
                                old.as_deref().unwrap_or("(none)"),
                                new.as_deref().unwrap_or("(none)")
                            ));
                        }
                        if changed.is_empty() {
                            t.push_str("every node's datacenter is as the providers say\n");
                        }
                        t
                    })?;
                }
                NodeCmd::Reset {
                    node,
                    hard,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    let a = fleet::reset(&ctl, &api, &node, hard, dry_run, yes).await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!(
                                "reset sent to {}\n",
                                a.result["node"].as_str().unwrap_or("")
                            )
                        })
                    })?;
                }
                NodeCmd::Rescue {
                    node,
                    ssh_key,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    let a =
                        fleet::rescue(&ctl, &api, &node, ssh_key.as_deref(), dry_run, yes).await?;
                    out::emit(&a, |a| action_text(a, |a| fleet::rescue_text(&a.result)))?;
                }
                NodeCmd::Replace {
                    old,
                    new_server,
                    provider,
                    boot_disk,
                    data_disk,
                    meta_disk,
                    wipe_labelled,
                    cancel_old,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    // under the lease its row names, taken by the admission before this arm ran
                    let a = fleet::replace_held(
                        &cfg,
                        &e,
                        &ctl,
                        &api,
                        &old,
                        &new_server,
                        provider.as_deref(),
                        boot_disk,
                        data_disk,
                        meta_disk,
                        wipe_labelled,
                        cancel_old,
                        dry_run,
                        yes,
                        admitted.op(),
                    )
                    .await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                NodeCmd::Token {
                    cmd: NodeTokenCmd::Renew { dry_run },
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = fleet::token_renew(&cfg, &e, &ctl, dry_run).await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            let n = a.result["renewed"].as_array().map_or(0, |v| v.len());
                            format!("{n} node token(s) renewed\n")
                        })
                    })?;
                }
                NodeCmd::Token {
                    cmd: NodeTokenCmd::Give { node, dry_run },
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let ops = ops_for(&cfg, &e).await?;
                    let a = fleet::token_give(&cfg, &e, &ops, &node, dry_run).await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                NodeCmd::Logs {
                    node,
                    boot,
                    follow,
                    since,
                    level,
                    limit,
                } => {
                    node_logs::run(&ctl, &node, boot, follow, since, level.as_deref(), limit)
                        .await?;
                }
                NodeCmd::List => {
                    let statuses = ctl.statuses().await?;
                    let t = azinit::util::now();
                    let nodes: Vec<NodeListRow> = ctl
                        .nodes(None)
                        .await?
                        .into_iter()
                        .map(|n| {
                            let st = statuses.iter().find(|s| s.node_id == n.id);
                            NodeListRow {
                                release: st.and_then(|s| s.release.clone()),
                                ready: st.map(|s| s.ready).unwrap_or(false),
                                reported_at: st.and_then(|s| s.reported_at),
                                heartbeat_age_secs: st.and_then(|s| s.age_at(t)),
                                node: n,
                            }
                        })
                        .collect();
                    out::emit(&json!({ "nodes": nodes }), |_| {
                        let mut out = String::new();
                        for r in &nodes {
                            out.push_str(&format!(
                                "{:<4} id {:<3} block {:<3} slot {} {:<22} {:<28} release {:<8} ready {} seen {}\n",
                                r.node.name,
                                r.node.id,
                                r.node.block_id,
                                r.node.slot,
                                r.node.cluster_addr,
                                r.node.public_url,
                                r.release.clone().unwrap_or("-".into()),
                                r.ready,
                                r.heartbeat_age_secs
                                    .map(|a| azinit::util::human_secs(a) + " ago")
                                    .unwrap_or("never".into())
                            ));
                        }
                        out
                    })?;
                }
            }
        }
        Cmd::Bucket { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                BucketCmd::Create {
                    name,
                    block,
                    quota,
                    canary,
                    retention_days,
                } => {
                    let b = match block {
                        Some(b) => ctl.block_by_name(&b).await?,
                        None => {
                            let ops = ops_for(&cfg, &e).await?;
                            sites::pick_block(&ops, None).await?
                        }
                    };
                    let bu = ctl
                        .bucket_create(
                            &name,
                            &b,
                            control::parse_size(&quota)?,
                            canary,
                            retention_days,
                        )
                        .await?;
                    let a = done(
                        "bucket create",
                        format!(
                            "bucket {} on block {} quota {} canary {}",
                            bu.name,
                            b.name,
                            bu.quota_bytes.iec(),
                            bu.canary
                        ),
                        json!({"bucket": bu.name, "block": b.name}),
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                BucketCmd::List { block } => {
                    let bid = match block {
                        Some(b) => Some(ctl.block_by_name(&b).await?.id),
                        None => None,
                    };
                    let buckets = ctl.buckets(bid).await?;
                    // the moves whose sweep is pending (AzCtl's Finish move, OD21)
                    let pending = fleet::sweeps_pending(&ctl).await?;
                    let doc = json!({ "buckets": buckets, "sweeps_pending": pending });
                    out::emit(&doc, |_| {
                        let mut t = String::new();
                        for b in &buckets {
                            t.push_str(&format!(
                                "{:<30} block {:<3} quota {:<10} ro {} canary {} retention {}d{}{}\n",
                                b.name,
                                b.block_id,
                                b.quota_bytes.iec(),
                                b.read_only,
                                b.canary,
                                b.retention_days.get(),
                                b.deleted_at.map(|_| " DELETED").unwrap_or(""),
                                if pending.contains(&b.name) {
                                    " SWEEP PENDING (azctl bucket sweep)"
                                } else {
                                    ""
                                }
                            ));
                        }
                        t
                    })?;
                }
                BucketCmd::Set {
                    name,
                    read_only,
                    canary,
                    quota,
                    retention_days,
                } => {
                    live_guard(&cfg, &e, yes).await?;
                    let q = quota.map(|q| control::parse_size(&q)).transpose()?;
                    ctl.bucket_set(&name, read_only, canary, q, retention_days)
                        .await?;
                    let a = done(
                        "bucket set",
                        format!("updated {name}"),
                        json!({ "bucket": name }),
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                BucketCmd::Move {
                    name,
                    to,
                    finish,
                    dry_run,
                } => {
                    // the command table asks in live before this arm runs (a plan asks nothing)
                    // under the lease its row names, taken by the admission before this arm ran; a
                    // plan holds none
                    let a = if dry_run {
                        fleet::bucket_move_plan(&ctl, &name, &to, finish, yes).await?
                    } else if finish {
                        let ops = ops_for(&cfg, &e).await?;
                        fleet::bucket_finish_held(&ops, &name, yes, admitted.held()?).await?
                    } else {
                        fleet::bucket_move_action_held(&ctl, &name, &to, yes, admitted.held()?)
                            .await?
                    };
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                BucketCmd::Sweep { name } => {
                    // under the lease its row names, taken by the admission before this arm ran
                    // (X-DELTA-OPS-CMD-1: the arm took none, and the row said it did)
                    let swept = fleet::run_pending_sweep(&ctl, &name, admitted.held()?).await?;
                    let summary = if swept {
                        format!("the sweep of {name}'s move is done")
                    } else {
                        format!("{name} has no move whose sweep is pending")
                    };
                    let a = done(
                        "bucket sweep",
                        summary,
                        json!({ "bucket": name, "swept": swept }),
                    );
                    out::emit(&a, |a| action_text(a, |a| format!("{}\n", a.summary)))?;
                }
                BucketCmd::Delete { name } => {
                    if !config::confirm(
                        &format!("mark bucket {name} deleted (purged after 30 days)?"),
                        yes,
                    )? {
                        return Ok(1);
                    }
                    ctl.bucket_delete(&name).await?;
                    let a = done(
                        "bucket delete",
                        format!("bucket {name} marked deleted"),
                        json!({ "bucket": name }),
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
            }
        }
        Cmd::Key { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                KeyCmd::Create {
                    bucket,
                    perms,
                    prefix,
                    expires,
                    backup_host: folder,
                } => {
                    let rights = key_rights(&perms, prefix.as_deref())?;
                    let bu = ctl
                        .buckets(None)
                        .await?
                        .into_iter()
                        .find(|b| b.name == bucket)
                        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no bucket {bucket}")))?;
                    let b = ctl
                        .blocks()
                        .await?
                        .into_iter()
                        .find(|b| b.id == bu.block_id)
                        .ok_or_else(|| anyhow::anyhow!("block gone"))?;
                    let secs = azlin_proto::time::parse_duration_secs(&expires)
                        .ok_or_else(|| out::err(out::USAGE, "bad duration"))?;
                    // a folder that cannot take the files is told before there is a key
                    let place = folder.as_deref().map(backup_host::Place::new).transpose()?;
                    // M13: a key of up to a year on a customer's bucket: asked in live, in the
                    // audit trail before it exists
                    audited_grant(
                        &ctl,
                        &e,
                        yes,
                        "key-create",
                        &format!("{bucket} {} {expires}", rights.text()),
                    )
                    .await?;
                    let new = ctl.key_create_for(&bu, &b, &rights, secs).await?;
                    if let Some(place) = place {
                        let a = key_to_host(&ctl, &bu, &b, &rights, new, &place).await?;
                        out::emit(&a, |a| format!("{}\n", a.summary))?;
                    } else {
                        let (akid, secret) = (new.id, new.secret.expose());
                        // the one document that carries a secret: shown once, as the text does
                        out::emit(
                            &json!({"access_key_id": akid, "secret_access_key": secret}),
                            |_| {
                                format!("access_key_id={akid}\nsecret_access_key={secret}\n(shown once; nodes accept it after their next poll)\n")
                            },
                        )?;
                    }
                }
                KeyCmd::Revoke { id } => {
                    live_guard(&cfg, &e, yes).await?;
                    ctl.key_revoke(&id).await?;
                    let a = done("key revoke", format!("revoked {id}"), json!({ "id": id }));
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
            }
        }
        Cmd::Creds {
            bucket,
            drive,
            perms,
        } => {
            let e = env_of(&cfg, &env)?;
            // the environment the document names: a running dev stack never stands in for
            // trial or live
            let (ctl, block_id) = if env::Env::of(&e).is_dev() && dev::dev_json_present()? {
                let d = dev::load_dev()?;
                (dev::dev_ctl(&d), d.block_id)
            } else {
                let ctl = ctl_for(&cfg, &e).await?;
                let bu = ctl
                    .buckets(None)
                    .await?
                    .into_iter()
                    .find(|b| b.name == bucket)
                    .ok_or_else(|| out::err(out::NOT_FOUND, format!("no bucket {bucket}")))?;
                (ctl, bu.block_id)
            };
            let master = ctl.token_master()?;
            let p = azlin_proto::creds::Perms::parse(&perms)
                .filter(|p| !p.only_adds())
                .ok_or_else(|| out::err(out::USAGE, "perms rw|ro"))?;
            // M13: 12 hours on a customer's bucket: asked in live, in the audit trail first
            audited_grant(&ctl, &e, yes, "creds", &format!("{bucket} {drive} {perms}")).await?;
            let c = ctl.issue_creds(
                &master,
                block_id as u32,
                &bucket,
                &drive,
                p,
                Some("ctl".into()),
            );
            let doc = json!({"access_key_id": c.access_key_id, "secret_access_key": c.secret_access_key.expose(), "session_token": c.session_token.expose(), "expires_at": azlin_proto::time::rfc3339(c.expires_at)});
            let text = format!("{}\n", serde_json::to_string_pretty(&doc)?);
            out::emit(&doc, |_| text)?;
        }
        Cmd::Dev { cmd } => match cmd {
            DevCmd::Up {
                processes,
                vms,
                preset,
                nodes,
                layout,
                no_token,
                fast_raft,
                disks_per_node,
                fault_proxy,
                canary_release,
                profile,
                dry_run,
            } => {
                let choice =
                    devsim::up_choice(preset.as_deref(), nodes, layout.as_deref(), disks_per_node)?;
                let mut opts = devsim::up_opts(&choice, processes || !vms, profile);
                opts.no_token = no_token;
                opts.fast_raft = fast_raft;
                opts.fault_proxy = fault_proxy;
                opts.canary_release = canary_release;
                let a = devenv::up_sized(opts, &choice.sizing, dry_run).await?;
                out::emit(&a, |a| devenv::action_text(a, |_| String::new()))?;
            }
            DevCmd::Down { wipe, dry_run } => {
                let a = devenv::down(wipe, dry_run, yes).await?;
                out::emit(&a, |a| devenv::action_text(a, |_| String::new()))?;
            }
            DevCmd::Settings => {
                let r = localrun::report();
                out::emit(&r, localrun::report_text)?;
            }
            DevCmd::Status { quick } => {
                let d = if quick {
                    devenv::quick_status()
                } else {
                    dev::status().await?
                };
                out::emit(&d, dev::status_text)?;
            }
            DevCmd::Logs { node, lines } => {
                let d = dev::logs(node.as_deref(), lines)?;
                out::emit(&d, dev::logs_text)?;
            }
            DevCmd::ReplaceNode { name, keep_old } => {
                let nd = dev::replace_node(&name, keep_old).await?;
                say!(
                    "{}: registered in slot {} (s3 :{}, admin :{})",
                    nd.name,
                    nd.slot,
                    nd.s3,
                    nd.admin
                );
                // ready only after its slot audit (RC1); a VM boots first
                let boot = std::time::Duration::from_secs(900);
                let ok = ops::dev_admin_wait(&nd, boot, true).await;
                if keep_old {
                    dev::retire_node(&name).await?;
                    say!("{name}: stopped and forgotten (it had left the block)");
                }
                let a = done(
                    "dev replace-node",
                    format!(
                        "{} replaced by {} in slot {}{}",
                        name,
                        nd.name,
                        nd.slot,
                        if ok {
                            ""
                        } else {
                            " (not healthy yet: see its log)"
                        }
                    ),
                    json!({"old": name, "new": nd.name, "slot": nd.slot, "healthy": ok, "kept_old": keep_old}),
                );
                out::emit(&a, |a| format!("{}\n", a.summary))?;
                if !ok {
                    return Ok(1);
                }
            }
            DevCmd::AddServer { dc } => {
                let nd = dev::add_server(&dc).await?;
                let a = done(
                    "dev add-server",
                    format!(
                        "{} (node {}) in {dc}: its disks burned in; `azctl server adopt {} --dc {dc}`, `server confirm {}`, `map apply` take it in",
                        nd.name, nd.id, nd.id, nd.id
                    ),
                    json!({"name": nd.name, "id": nd.id, "dc": dc, "s3": nd.s3, "admin": nd.admin}),
                );
                out::emit(&a, |a| format!("{}\n", a.summary))?;
            }
            DevCmd::AddBlock { name, layout } => {
                let added = dev::add_block(&name, &layout, "local", None).await?;
                let names: Vec<String> = added.iter().map(|n| n.name.clone()).collect();
                let a = done(
                    "dev add-block",
                    format!("block {name} ({layout}): {}", names.join(", ")),
                    json!({"block": name, "layout": layout, "nodes": names}),
                );
                out::emit(&a, |a| format!("{}\n", a.summary))?;
            }
            DevCmd::Node { action, name, dc } => {
                if action == "add" {
                    if let Some(n) = name {
                        return Err(out::err(
                            out::USAGE,
                            format!("`dev node add` takes no name ({n}): the server is named after its datacenter"),
                        ));
                    }
                    let added = devsim::node_add(dc.as_deref()).await?;
                    let a = done(
                        "dev node add",
                        added.summary(),
                        serde_json::to_value(&added)?,
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                } else if action == "status" {
                    // the node's `/admin/status` read through its type: a field the node does not
                    // write fails here, never reads as a default in a script (ARCH27 RF1, K9-1,
                    // K9-3..K9-5: the scripts read fields nobody wrote with curl and python)
                    let name = name.ok_or_else(|| {
                        out::err(out::USAGE, "`dev node status` needs the node's name")
                    })?;
                    let view = testing::dev_helpers::DevView::load()?;
                    let node = view.node(&name).cloned().ok_or_else(|| {
                        out::err(out::NOT_FOUND, format!("no node {name} in the environment"))
                    })?;
                    let st = testing::dev_helpers::node_status(&node)
                        .await
                        .map_err(|e| out::err(out::UNREACHABLE, e))?;
                    out::emit(&st, |st| {
                        format!(
                            "{name}: release {}, up {} s, ready {}, dev build {}\n",
                            if st.release.is_empty() {
                                "-"
                            } else {
                                st.release.as_str()
                            },
                            st.uptime_secs.get(),
                            st.ready,
                            st.dev_build
                        )
                    })?;
                } else {
                    let name = name.ok_or_else(|| {
                        out::err(
                            out::USAGE,
                            format!("`dev node {action}` needs the node's name"),
                        )
                    })?;
                    dev::node(&action, &name)?;
                    let a = done(
                        "dev node",
                        format!("{name}: {action}"),
                        json!({"node": name, "action": action}),
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
            }
            DevCmd::Rebalance { watch, every } => {
                if watch {
                    let mut busy = false;
                    let mut failed: Option<anyhow::Error> = None;
                    rebalance::watch(std::time::Duration::from_secs(every.max(1)), |v| {
                        if let Err(e) = out::line(v) {
                            failed = Some(e);
                            return false;
                        }
                        if !out::json() {
                            out_text!("{}", rebalance::view_text(v));
                        }
                        let moving = v.doc.state != rebalance::MoveState::Idle;
                        // done once it moved and rests again
                        let go_on = !(busy && !moving) && !crate::ctx::cancelled();
                        busy |= moving;
                        go_on
                    })
                    .await?;
                    if let Some(e) = failed {
                        return Err(e);
                    }
                } else {
                    let d = rebalance::rebalance().await?;
                    out::emit(&d, rebalance::doc_text)?;
                }
            }
            DevCmd::Disk { cmd } => match cmd {
                DevDiskCmd::Add {
                    node,
                    size,
                    dry_run,
                } => {
                    let size = devsim::parse_disk_size(size.as_deref())?;
                    if dry_run {
                        let a = devsim::disk_add_preview(&node, size)?;
                        out::emit(&a, Action::text)?;
                    } else {
                        let added = devsim::disk_add(&node, size).await?;
                        let a = done(
                            "dev disk add",
                            added.summary(),
                            serde_json::to_value(&added)?,
                        );
                        out::emit(&a, |a| format!("{}\n", a.summary))?;
                    }
                }
                DevDiskCmd::Evacuate {
                    node,
                    disk,
                    dry_run,
                } => {
                    let ops = ops_for(&cfg, dev::DEV_ENV).await?;
                    let a = devsim::disk_evacuate(&ops, &node, &disk, yes, dry_run).await?;
                    out::emit(&a, |a| {
                        devenv::action_text(a, |a| format!("{}\n", a.summary))
                    })?;
                }
            },
            DevCmd::Restart { part } => {
                let parts = dev::Part::parse(&part)?;
                let done_parts = dev::restart(&parts).await?;
                let a = done(
                    "dev restart",
                    format!("restarted: {}", done_parts.join(", ")),
                    json!({"part": part, "restarted": done_parts}),
                );
                out::emit(&a, |a| format!("{}\n", a.summary))?;
            }
            DevCmd::Keys { show_secrets } => {
                let k = devenv::keys(show_secrets)?;
                out::emit(&k, devenv::keys_text)?;
            }
            DevCmd::Drive { cmd } => {
                let a = match cmd {
                    devenv::DriveCmd::Create {
                        tier,
                        name,
                        show_secrets,
                        dry_run,
                    } => devenv::drive_create(&tier, &name, show_secrets, dry_run).await?,
                    devenv::DriveCmd::Delete { id, dry_run } => {
                        devenv::drive_delete(&id, dry_run, yes).await?
                    }
                };
                out::emit(&a, |a| devenv::action_text(a, devenv::result_text))?;
            }
            DevCmd::UseLocal { dry_run } => {
                let a = devenv::use_local(dry_run, yes)?;
                out::emit(&a, |a| devenv::action_text(a, devenv::result_text))?;
            }
            DevCmd::UseDefault { dry_run } => {
                let a = devenv::use_default(dry_run, yes)?;
                out::emit(&a, |a| devenv::action_text(a, devenv::result_text))?;
            }
            DevCmd::OpenAzdrive { azul, dry_run } => {
                let a = devenv::open_azdrive(azul.as_deref(), dry_run)?;
                out::emit(&a, |a| devenv::action_text(a, devenv::result_text))?;
            }
            DevCmd::Stack { cmd } => {
                return stack::run(cmd, &cfg, yes).await;
            }
        },
        Cmd::Test { cmd } => match cmd {
            TestCmd::E2e {
                processes,
                vms,
                no_up,
                keep,
                only,
            } => {
                let code = test_e2e(processes || !vms, no_up, keep, only).await?;
                record_suite(
                    "test-e2e",
                    if processes || !vms {
                        "processes"
                    } else {
                        "vms"
                    },
                    code,
                )
                .await;
                return Ok(code);
            }
            TestCmd::Chaos {
                processes,
                vms,
                scenario,
                list,
                random,
                minutes,
                seed,
                replay,
                quick,
                store,
                layout,
                no_dns,
                fault_proxy,
                no_up,
                keep,
            } => {
                if list {
                    testing::chaos::list();
                    say!();
                    testing::chaos_v1::list();
                    return Ok(0);
                }
                anyhow::ensure!(!no_dns, "--no-dns needs the VM mode (M1)");
                let what = format!(
                    "{} {} seed {seed}",
                    scenario.clone().unwrap_or_else(|| if quick {
                        "quick".into()
                    } else {
                        "all".into()
                    }),
                    layout
                );
                let code = test_chaos(ChaosOpts {
                    processes: processes || !vms,
                    scenario,
                    random: random || replay.is_some(),
                    minutes,
                    seed: replay.unwrap_or(seed),
                    quick,
                    store,
                    layout,
                    fault_proxy,
                    no_up,
                    keep,
                })
                .await?;
                record_suite("test-chaos", &what, code).await;
                return Ok(code);
            }
            TestCmd::Soak {
                minutes,
                seed,
                window_minutes,
                faults_per_hour,
                no_faults,
                heavy,
                budget,
                report,
                no_up,
                keep,
            } => {
                let o = testing::soak::SoakOpts {
                    minutes,
                    seed,
                    window_minutes,
                    faults: !no_faults,
                    faults_per_hour,
                    heavy,
                    budget_bytes: control::parse_size(&budget)?.get(),
                };
                let code = test_soak(o, report, no_up, keep).await?;
                record_suite("test-soak", &format!("{minutes} min seed {seed}"), code).await;
                return Ok(code);
            }
            TestCmd::Gui { azul, only } => {
                let d = dev::load_dev()?;
                let suite = testing::gui::run(testing::gui::GuiOpts {
                    azul,
                    only,
                    token_url: d.token_url.clone(),
                    relay: d.iroh_relay.clone(),
                    dev_state: dev::state_dir(),
                })
                .await;
                return Ok(testing::summary(&[suite]));
            }
            TestCmd::Differential {
                processes: _,
                ops,
                seed,
                no_up,
                require_references,
            } => {
                let started_here = dev::started_here(no_up)?;
                if started_here {
                    dev::up(dev::UpOpts {
                        processes: true,
                        nodes: 0,
                        layout: "2+1".into(),
                        no_token: true,
                        fast_raft: true,
                        disks_per_node: 2,
                        extra_node_args: vec![],
                        fault_proxy: false,
                        canary_release: None,
                        target: None,
                        store: None,
                    })
                    .await?;
                }
                let d = dev::load_dev()?;
                let t = dev_target(&d, "d_diff")?;
                let suite = testing::differential::run(
                    &t,
                    testing::differential::DiffOpts {
                        ops,
                        seed,
                        require_references,
                    },
                )
                .await;
                let code = testing::summary(&[suite]);
                let down = if started_here {
                    dev::down(true).await
                } else {
                    Ok(())
                };
                // after the stack this run started is gone: a row written before would go with it
                // unsaid, and written now it says that it cannot be (a stack that would not stop
                // takes the row, and then its error is the run's)
                record_suite("test-differential", &format!("{ops} ops seed {seed}"), code).await;
                down?;
                return Ok(code);
            }
            TestCmd::S3tests {
                processes: _,
                no_up,
            } => {
                let started_here = dev::started_here(no_up)?;
                if started_here {
                    dev::up(dev::UpOpts {
                        processes: true,
                        nodes: 0,
                        layout: "2+1".into(),
                        no_token: true,
                        fast_raft: true,
                        disks_per_node: 2,
                        extra_node_args: vec![],
                        fault_proxy: false,
                        canary_release: None,
                        target: None,
                        store: None,
                    })
                    .await?;
                }
                let ctl = dev::dev_ctl(&dev::load_dev()?);
                let suite = testing::s3tests::run(&ctl).await;
                let code = testing::summary(&[suite]);
                if started_here {
                    dev::down(true).await?;
                }
                return Ok(code);
            }
            TestCmd::Warp {
                processes: _,
                duration,
                mode,
                baseline,
            } => {
                let suite = testing::warp::run(&duration, &mode, baseline.as_deref()).await;
                return Ok(testing::summary(&[suite]));
            }
            TestCmd::Overflow {
                processes: _,
                no_up,
            } => {
                let started_here = dev::started_here(no_up)?;
                if started_here {
                    dev::up(dev::UpOpts {
                        processes: true,
                        nodes: 0,
                        layout: "2+1".into(),
                        no_token: true,
                        fast_raft: true,
                        disks_per_node: 1,
                        extra_node_args: vec![],
                        fault_proxy: false,
                        canary_release: None,
                        target: None,
                        store: None,
                    })
                    .await?;
                }
                let d = dev::load_dev()?;
                let t = dev_target(&d, "d_overflow_ctl")?;
                let suites = testing::overflow::run(&t).await;
                let code = testing::summary(&suites);
                if started_here {
                    dev::down(true).await?;
                }
                return Ok(code);
            }
            TestCmd::Providers { no_up } => {
                let started_here = dev::started_here(no_up)?;
                if started_here {
                    dev::up(dev::UpOpts {
                        processes: true,
                        nodes: 0,
                        layout: "2+1".into(),
                        no_token: true,
                        fast_raft: true,
                        disks_per_node: 1,
                        extra_node_args: vec![],
                        fault_proxy: false,
                        canary_release: None,
                        target: None,
                        store: None,
                    })
                    .await?;
                }
                let ctl = dev::dev_ctl(&dev::load_dev()?);
                let suite = providers::adapters::suite::run(&ctl).await;
                let code = testing::summary(&[suite]);
                if started_here {
                    dev::down(true).await?;
                }
                return Ok(code);
            }
            TestCmd::Purchase { quick } => {
                let view = testing::dev_helpers::DevView::load().map_err(|_| {
                    anyhow::anyhow!(
                        "no running environment: `azctl dev up --processes` (or local/up.sh) first"
                    )
                })?;
                let suite = testing::purchase::run(&view, quick).await;
                let code = testing::summary(&[suite]);
                record_suite("test-purchase", "dev", code).await;
                return Ok(code);
            }
            TestCmd::Money => {
                let view = testing::dev_helpers::DevView::load().map_err(|_| {
                    anyhow::anyhow!(
                        "no running environment: `azctl dev up --processes` (or local/up.sh) first"
                    )
                })?;
                let suite = testing::money::run(&view).await;
                let code = testing::summary(&[suite]);
                record_suite("test-money", "dev", code).await;
                return Ok(code);
            }
            TestCmd::Contract => {
                let view = testing::dev_helpers::DevView::load().map_err(|_| {
                    anyhow::anyhow!(
                        "no running environment: `azctl dev up --processes` (or local/up.sh) first"
                    )
                })?;
                let suite = testing::contract::run(&view).await;
                let code = testing::summary(&[suite]);
                record_suite("test-contract", "dev", code).await;
                return Ok(code);
            }
            TestCmd::Cli { no_up } => {
                // the block store's commands on a 2+1 block, the storage v1 commands on stage 0
                // (one node, 12 directory disks under the signed map); with --no-up the suite of
                // the running environment
                let started_here = dev::started_here(no_up)?;
                let up = |nodes: u32, layout: &str, disks_per_node: u32| dev::UpOpts {
                    processes: true,
                    nodes,
                    layout: layout.into(),
                    no_token: false,
                    fast_raft: true,
                    disks_per_node,
                    extra_node_args: vec![],
                    fault_proxy: false,
                    canary_release: None,
                    target: None,
                    store: None,
                };
                let mut suites = Vec::new();
                if started_here {
                    dev::up(up(0, "2+1", 1)).await?;
                    suites.push(testing::cli::run(&testing::dev_helpers::DevView::load()?).await);
                    dev::down(true).await?;
                    dev::up(up(1, "4+2", 12)).await?;
                    suites.push(
                        testing::cli::run_stage0(&testing::dev_helpers::DevView::load()?).await,
                    );
                    dev::down(true).await?;
                } else {
                    let view = testing::dev_helpers::DevView::load()?;
                    let servers = view.dev.nodes.len();
                    suites.push(match view.dev.store_kind() {
                        devsim::StoreKind::V1 if servers == 1 => {
                            testing::cli::run_stage0(&view).await
                        }
                        devsim::StoreKind::V1 => anyhow::bail!(
                            "{servers} servers on the cluster map run, and this suite has commands for one server (`dev up --preset stage0`) or for a block (`dev up --layout 2+1`)"
                        ),
                        devsim::StoreKind::Block => testing::cli::run(&view).await,
                    });
                }
                let code = testing::summary(&suites);
                record_suite("test-cli", "dev", code).await;
                return Ok(code);
            }
            TestCmd::Kernel { profile, keep } => {
                let all = vm::Target::names();
                let wanted: Vec<String> =
                    if profile.is_empty() || profile.iter().any(|t| t == "all") {
                        all.iter()
                            .map(|t| t.to_string())
                            .filter(|t| {
                                profile.iter().any(|x| x == "all")
                                    || testing::kernel::Target::parse(t)
                                        .and_then(|t| t.kernel())
                                        .is_ok()
                            })
                            .collect()
                    } else {
                        profile
                    };
                anyhow::ensure!(
                    !wanted.is_empty(),
                    "no kernel in iso/out/images/: `azctl build --kernels` or download the CI artifact"
                );
                let mut suites = Vec::new();
                for t in wanted {
                    suites
                        .push(testing::kernel::boot_test(vm::Target::for_profile(&t)?, keep).await);
                }
                return Ok(testing::summary(&suites));
            }
            #[cfg(all(feature = "dev", feature = "native-test"))]
            TestCmd::Native {
                only,
                rounds,
                kills,
                second_kills,
                sync_kills,
                azdrive,
                seed,
                folder,
            } => {
                let args = testing::native_e2e::Args {
                    only,
                    rounds,
                    kills,
                    second_kills,
                    sync_kills,
                    azdrive,
                    seed,
                    folder,
                };
                let suite = testing::native_e2e::run(&args).await?;
                return Ok(testing::summary(&[suite]));
            }
            #[cfg(all(feature = "dev", feature = "native-test"))]
            TestCmd::NativeDevice { orders } => {
                return testing::native_e2e::device::run(&orders).await;
            }
            #[cfg(feature = "dev")]
            TestCmd::Sim {
                seeds,
                start_seed,
                ops,
                clients,
                layout,
                verbose,
                store,
                stage,
                hours,
                writes,
                faults_per_hour,
            } => {
                if store {
                    let o = testing::sim_store::StoreSimOpts {
                        seeds,
                        start_seed,
                        hours,
                        writes,
                        stage,
                        faults_per_hour,
                        verbose,
                    };
                    say!(
                        "== store sim: {seeds} seeds from {start_seed}, stage {stage}, {hours} h of faults ({faults_per_hour}/h), {writes} writes"
                    );
                    let suite =
                        tokio::task::spawn_blocking(move || testing::sim_store::run(&o)).await?;
                    return Ok(testing::summary(&[suite]));
                }
                let (k, m) = control::parse_layout(&layout)?;
                let o = testing::sim::SimOpts {
                    seeds,
                    start_seed,
                    ops,
                    clients,
                    k,
                    m,
                    verbose,
                };
                say!(
                    "== sim: {} seeds from {}, {}+{}, {} clients x {} ops",
                    seeds,
                    start_seed,
                    k,
                    m,
                    clients,
                    ops
                );
                let suite = tokio::task::spawn_blocking(move || testing::sim::run(&o)).await?;
                return Ok(testing::summary(&[suite]));
            }
        },
        Cmd::Build {
            cmd,
            all,
            host,
            image_binaries,
            kernels,
            images,
            offline,
            release,
            image,
        } => match cmd {
            Some(BuildCmd::Fetch { only, sync }) => build::fetch(only.as_deref(), sync).await?,
            Some(BuildCmd::CheckInputs { kernel, cves, all }) => {
                return inputs::check(inputs::CheckOpts {
                    kernel,
                    cves,
                    all,
                    json: out::json(),
                })
                .await;
            }
            Some(BuildCmd::BumpKernel { version }) => inputs::bump_kernel(version).await?,
            None => {
                build::build(build::BuildOpts {
                    all,
                    host,
                    image_binaries,
                    kernels,
                    images,
                    offline,
                    image_slugs: image,
                    release,
                })
                .await?
            }
        },
        Cmd::Revoke {
            drive,
            member,
            dry_run,
        } => {
            let e = env_of(&cfg, &env)?;
            live_guard_unless(&cfg, dry_run, &e, yes).await?;
            let ctl = ctl_for(&cfg, &e).await?;
            let a = incident::revoke(&ctl, &drive, member.as_deref(), dry_run).await?;
            out::emit(&a, |a| {
                action_text(a, |_| {
                    format!(
                        "revoked {drive}{}\n",
                        member
                            .as_ref()
                            .map(|m| format!(" member {m}"))
                            .unwrap_or_default()
                    )
                })
            })?;
        }
        Cmd::Secrets { cmd } => {
            let e = env_of(&cfg, &env)?;
            // the local environment's secrets are its own throwaway repo and test identity (the
            // ones its backups are encrypted to), never the operator's
            if env::Env::of(&e).is_dev() {
                dev::dev_secret_env_public();
            }
            let mut cfg2 = cfg.clone();
            match cmd {
                SecretsCmd::Init {
                    local,
                    dry_run: true,
                } => {
                    let a = secrets::init_plan(&cfg2, local)?;
                    out::emit(&a, Action::text)?;
                }
                SecretsCmd::Init {
                    local,
                    dry_run: false,
                } => {
                    let done_init = secrets::init(&mut cfg2, local)?;
                    out::emit(&secrets_init_action(&done_init), |a| {
                        secrets_init_text(a, done_init.recovery.as_ref())
                    })?;
                    // the key reached the person: only now it is not handed out again
                    if done_init.recovery.is_some() {
                        if let Err(e) = secrets::recovery_handed_over() {
                            errln!("warning: {e:#}");
                        }
                    }
                }
                SecretsCmd::Edit { file } => secrets::edit(&cfg, &file)?,
                SecretsCmd::Get { path } => {
                    no_secret_documents("secrets get")?;
                    outln!("{}", secrets::get(&cfg, &path)?)
                }
                SecretsCmd::Set { path, value } => {
                    let value = config::secret_arg(&value, &format!("the value of {path}"))?;
                    secrets::set(&cfg, &path, &value)?;
                    let a = done(
                        "secrets set",
                        format!("set {path}"),
                        json!({ "path": path }),
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                SecretsCmd::List => {
                    let d = secrets::list_doc(&cfg)?;
                    out::emit(&d, secrets::list_text)?;
                }
                SecretsCmd::Recipients => {
                    let list = sealed_to::show(&secrets::repo(&cfg, true)?)?;
                    out::emit(&list, sealed_to::Answer::text)?;
                }
                SecretsCmd::AcceptRecipients { fingerprint } => {
                    let repo = secrets::repo(&cfg, true)?;
                    sealed_to::accept(&repo, &fingerprint)?;
                    out::emit(&sealed_to::show(&repo)?, sealed_to::Answer::text)?;
                }
                SecretsCmd::Status => {
                    let d = secrets::status_doc(&cfg, &e).await?;
                    out::emit(&d, secrets::status_text)?;
                }
                SecretsCmd::Push { what, dry_run } => {
                    let Some(target) = secrets::push_target(&what) else {
                        let why =
                            format!("`secrets push` knows token-server and watcher, not {what}");
                        return Err(out::err(out::USAGE, why));
                    };
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let pushed = secrets::push(&cfg, &e, target, dry_run).await?;
                    out::emit(&pushed.action(&e, dry_run), Action::text)?;
                }
                SecretsCmd::Rotate {
                    name,
                    target,
                    all,
                    dry_run,
                } => {
                    let per_node = name == "node-admin";
                    if !per_node && (target.is_some() || all) {
                        let why = format!("{name} takes no node: only `node-admin` does");
                        return Err(out::err(out::USAGE, why));
                    }
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    if per_node {
                        let t = target.as_deref();
                        let a = node_admin::rotate(&cfg, &e, t, all, yes, dry_run).await?;
                        out::emit(&a, |a| action_text(a, node_admin_text))?;
                        return Ok(finding(dry_run || node_admin::all_done(&a, "rotated")));
                    }
                    if name == "box-keys" {
                        let a = box_keys::rotate(&cfg, &e, yes, dry_run).await?;
                        out::emit(&a, |a| action_text(a, out::done_line))?;
                        return Ok(0);
                    }
                    if name == "identity" {
                        let (mut a, recovery) = secrets::rotate_identity(&cfg, yes, dry_run)?;
                        // the answer to the person who ran it, as `secrets init` gives it
                        if let Some(k) = &recovery {
                            a.result["recovery_key"] = json!(k.expose());
                        }
                        out::emit(&a, |a| {
                            if a.dry_run {
                                a.text()
                            } else {
                                secrets_init_text(a, recovery.as_ref())
                            }
                        })?;
                        if recovery.is_some() {
                            if let Err(e) = secrets::recovery_handed_over() {
                                errln!("warning: {e:#}");
                            }
                        }
                        if !dry_run {
                            tell_the_servers_the_recipients(&cfg, &e).await?;
                        }
                        return Ok(0);
                    }
                    // under the lease its row names, taken by the admission before this arm ran
                    // (a plan holds none)
                    let a = secrets::rotate_admitted(&cfg, &e, &name, yes, dry_run, admitted.op())
                        .await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                SecretsCmd::Anchor { node, all, dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a =
                        node_admin::anchor(&cfg, &e, node.as_deref(), all, yes, dry_run).await?;
                    out::emit(&a, |a| action_text(a, node_admin_text))?;
                    return Ok(finding(dry_run || node_admin::all_done(&a, "anchored")));
                }
                SecretsCmd::IssuerKeys { year, dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = secrets::issuer_keys(&cfg, &e, year, dry_run).await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                SecretsCmd::AddRecipient { pubkey } => {
                    secrets::add_recipient(&cfg, &pubkey)?;
                    tell_the_servers_the_recipients(&cfg, &e).await?;
                }
                SecretsCmd::RemoveRecipient { pubkey } => {
                    secrets::remove_recipient(&cfg, &pubkey)?;
                    tell_the_servers_the_recipients(&cfg, &e).await?;
                }
            }
        }
        Cmd::Providers { cmd } => {
            let e = env_of(&cfg, &env)?;
            match cmd {
                ProvidersCmd::Types => {
                    let d = providers::schema::types_doc();
                    out::emit(&d, providers::schema::types_text)?;
                }
                ProvidersCmd::List => {
                    let d = providers::configured::list_doc(&cfg, &e);
                    out::emit(&d, providers::configured::list_text)?;
                }
                ProvidersCmd::Add {
                    name,
                    kind,
                    set,
                    dry_run,
                } => {
                    let values = providers::configured::read_values(&kind, &set)?;
                    let mut c = cfg;
                    let a = providers::configured::add(&mut c, &e, &name, &kind, &values, dry_run)?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                ProvidersCmd::Set { name, set, dry_run } => {
                    let kind = providers::configured::named(&cfg, &e, &name)?.kind.id;
                    let values = providers::configured::read_values(kind, &set)?;
                    let mut c = cfg;
                    let a = providers::configured::set(&mut c, &e, &name, &values, dry_run)?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                ProvidersCmd::Remove { name, dry_run } => {
                    let mut c = cfg;
                    let a = providers::configured::remove(&mut c, &e, &name, dry_run)?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                ProvidersCmd::Status { dry_run } => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    let d = providers::status_doc(&api, &ctl).await?;
                    out::emit(&d, providers::status_text)?;
                }
            }
        }
        Cmd::Lb { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                LbCmd::Sync { dry_run } => {
                    if providers::needs_plan_or_yes(out::json(), dry_run, yes) {
                        let q = "lb sync changes the records at Cloudflare: see its plan first (--dry-run)";
                        return Err(out::needs_confirmation(q));
                    }
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = golive::dns_sync(&cfg, &e, &ctl, dry_run, yes).await?;
                    out::emit(&a, |a| {
                        let mut t = String::new();
                        let list = |k: &str| -> Vec<String> {
                            a.details[k]
                                .as_array()
                                .map(|v| {
                                    v.iter()
                                        .filter_map(|x| x.as_str().map(String::from))
                                        .collect()
                                })
                                .unwrap_or_default()
                        };
                        for c in list("creates") {
                            t.push_str(&format!("created {c}\n"));
                        }
                        for u in list("updates") {
                            t.push_str(&format!("updated {u}\n"));
                        }
                        for d in list("deletes") {
                            t.push_str(&format!("deleted {d}\n"));
                        }
                        if a.dry_run {
                            t.push_str("(dry run: nothing was changed)\n");
                        } else {
                            t.push_str("in sync\n");
                        }
                        t
                    })?;
                }
            }
        }
        Cmd::Dns { cmd } => {
            let e = env_of(&cfg, &env)?;
            if let DnsCmd::Check = cmd {
                // no Turso: ctl.toml's DNS provider and its token in the secrets repo only
                let api = providers::Api::new(cfg.clone(), e.clone(), false);
                let Some(p) = providers::failover_dns(&cfg, &e)? else {
                    return Err(out::err(
                        out::NOT_CONFIGURED,
                        format!("no provider of {e} keeps DNS records: the failover domain has no DNS provider (`azctl providers types`)"),
                    ));
                };
                let zone_id = p.field(providers::ZONE_FIELD);
                let domain = providers::failover_domain(&cfg, &e);
                let doc = providers::adapter_of(&p)?
                    .dns_check(&api, &p, zone_id.as_deref(), &domain)
                    .await
                    .ok_or_else(|| {
                        out::err(
                            out::REFUSED,
                            format!("provider {} ({}) has nothing to check", p.name, p.kind.id),
                        )
                    })?;
                out::emit(&doc, providers::adapter::check_text)?;
                return Ok(finding(doc.ok));
            }
            if let DnsCmd::Stale { node } = &cmd {
                let ops = ops_for(&cfg, &e).await?;
                let d = netops::stale(&ops, node.as_deref()).await?;
                out::emit(&d, netops::stale_text)?;
                return Ok(0);
            }
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                DnsCmd::Check | DnsCmd::Stale { .. } => {}
                DnsCmd::Forget {
                    name,
                    node,
                    all,
                    dry_run,
                } => {
                    let a = netops::forget(&ctl, &name, node.as_deref(), all, dry_run, yes).await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!(
                                "{} is forgotten at the nodes' next poll\n",
                                a.result["name"].as_str().unwrap_or("?")
                            )
                        })
                    })?;
                }
                DnsCmd::Rdns { dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = golive::dns_rdns(&cfg, &e, &ctl, dry_run).await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!(
                                "{} PTR records set\n",
                                a.result["set"].as_u64().unwrap_or(0)
                            )
                        })
                    })?;
                }
                DnsCmd::Failover { cmd } => match cmd {
                    FailoverCmd::Status => {
                        let st = failover::status(&cfg, &e, &ctl, true).await?;
                        out::emit(&st, failover::status_text)?;
                        return Ok(finding(!st.on || st.certs.iter().all(|c| !c.due)));
                    }
                    FailoverCmd::Enable { dry_run } => {
                        live_guard_unless(&cfg, dry_run, &e, yes).await?;
                        let a = failover::enable(&cfg, &e, &ctl, dry_run, yes).await?;
                        out::emit(&a, |a| {
                            action_text(a, |a| {
                                format!(
                                    "the failover domain {} is on\n",
                                    a.result["domain"].as_str().unwrap_or("?")
                                )
                            })
                        })?;
                    }
                    FailoverCmd::Disable { dry_run } => {
                        live_guard_unless(&cfg, dry_run, &e, yes).await?;
                        let a = failover::disable(&cfg, &e, &ctl, dry_run).await?;
                        out::emit(&a, |a| {
                            action_text(a, |a| {
                                format!(
                                    "the failover domain {} is off\n",
                                    a.result["domain"].as_str().unwrap_or("?")
                                )
                            })
                        })?;
                    }
                },
            }
        }
        Cmd::Vswitch { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ops = ops_for(&cfg, &e).await?;
            match cmd {
                VswitchCmd::Status { block } => {
                    let d = netops::vswitch_status(&ops, block.as_deref()).await?;
                    out::emit(&d, netops::vswitch_text)?;
                    return Ok(finding(d.ok));
                }
                VswitchCmd::Set {
                    vlan,
                    subnet,
                    mtu,
                    block,
                    node,
                    address,
                    off,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let o = netops::VswitchOpts {
                        block,
                        node,
                        address,
                        vlan,
                        subnet,
                        mtu,
                        off,
                        dry_run,
                        yes,
                    };
                    let a = netops::vswitch_set(&ops, &o).await?;
                    out::emit(&a, |a| {
                        action_text(a, |_| {
                            "the vSwitch is set; `azctl vswitch status` shows it\n".to_string()
                        })
                    })?;
                }
            }
        }
        Cmd::Firewall {
            cmd:
                FirewallCmd::Set {
                    node,
                    block,
                    enabled,
                    dry_run,
                },
        } => {
            let e = env_of(&cfg, &env)?;
            live_guard_unless(&cfg, dry_run, &e, yes).await?;
            let ops = ops_for(&cfg, &e).await?;
            let o = firewall::SetOpts {
                node,
                block,
                enabled,
                dry_run,
                yes,
            };
            let a = firewall::set(&ops, &o).await?;
            out::emit(&a, |a| {
                action_text(a, |_| {
                    "set; `azctl firewall status` shows every node's firewall\n".to_string()
                })
            })?;
        }
        Cmd::Firewall {
            cmd: FirewallCmd::Status { block },
        } => {
            let e = env_of(&cfg, &env)?;
            let ops = ops_for(&cfg, &e).await?;
            let api = providers::Api::new(cfg.clone(), e.clone(), false);
            let d = firewall::status_doc(&ops, &api, block.as_deref()).await?;
            out::emit(&d, firewall::status_text)?;
            return Ok(finding(d.ok));
        }
        Cmd::Firewall {
            cmd:
                FirewallCmd::Sync {
                    block,
                    admin_from,
                    dry_run,
                },
        } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            if providers::needs_plan_or_yes(out::json(), dry_run, yes) {
                let q = "firewall sync changes the providers' firewalls";
                return Err(out::needs_confirmation(q));
            }
            live_guard_unless(&cfg, dry_run, &e, yes).await?;
            let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
            let next = "azctl firewall sync --yes (with the same --block and --admin-from)";
            let a = firewall::sync(&cfg, &e, &ctl, &api, block.as_deref(), admin_from, dry_run)
                .await
                .map_err(|err| api.halfway(err, next))?;
            out::emit(&a, |a| {
                action_text(a, |a| {
                    let n = a.result["applied"].as_u64().unwrap_or(0);
                    format!("{n} firewall(s) set\n")
                })
            })?;
        }
        Cmd::Cert { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            enum CertRun {
                Issue(cert::IssueOpts),
                Import(std::path::PathBuf, std::path::PathBuf, bool),
            }
            let run = match cmd {
                CertCmd::Status => {
                    let d = cert::status_doc(&cfg, &e, &ctl).await?;
                    out::emit(&d, cert::status_text)?;
                    return Ok(finding(d.all_fresh()));
                }
                CertCmd::Schedule { dry_run } => {
                    let a = cert::schedule(&e, dry_run)?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!(
                                "written; load it with: {}\n",
                                a.result["load"].as_str().unwrap_or("")
                            )
                        })
                    })?;
                    return Ok(0);
                }
                CertCmd::Issue {
                    staging,
                    directory,
                    failover,
                    dry_run,
                } => {
                    let o = cert::IssueOpts {
                        staging,
                        directory,
                        only_when_due: false,
                        dry_run,
                        failover,
                    };
                    CertRun::Issue(o)
                }
                CertCmd::Renew {
                    staging,
                    directory,
                    failover,
                    force,
                    dry_run,
                } => {
                    let o = cert::IssueOpts {
                        staging,
                        directory,
                        only_when_due: !force,
                        dry_run,
                        failover,
                    };
                    CertRun::Issue(o)
                }
                CertCmd::Import { cert, key, dry_run } => CertRun::Import(cert, key, dry_run),
                CertCmd::Setup {
                    challenge_zone,
                    resolver,
                    directory,
                    enable,
                    dry_run,
                } => {
                    if enable {
                        live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    }
                    let o = cert_setup::SetupOpts {
                        resolver,
                        directory,
                        zone: challenge_zone,
                        enable,
                        dry_run,
                    };
                    let d = cert_setup::setup(&cfg, &e, &ctl, o).await?;
                    out::emit(&d, cert_setup::setup_text)?;
                    return Ok(finding(d.all_ok));
                }
                CertCmd::RetireShared { dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = cert::retire_shared(&ctl, dry_run).await?;
                    out::emit(&a, |a| {
                        action_text(a, |_| {
                            "the shared certificate rows are gone: every node serves its own\n"
                                .to_string()
                        })
                    })?;
                    return Ok(0);
                }
            };
            let a = match run {
                CertRun::Issue(o) => {
                    live_guard_unless(&cfg, o.dry_run, &e, yes).await?;
                    cert::issue(&cfg, &e, &ctl, o).await?
                }
                CertRun::Import(c, k, dry_run) => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    cert::import(&cfg, &e, &ctl, &c, &k, dry_run).await?
                }
            };
            out::emit(&a, |a| {
                action_text(a, |a| {
                    if a.result["issued"] == false {
                        format!("{}\n", a.summary)
                    } else {
                        let until = a.result["not_after"].as_i64().unwrap_or(0);
                        let until = azlin_proto::time::rfc3339(until);
                        let table = if a.result["domain"].is_string() {
                            "tls_domain_certs"
                        } else {
                            "tls_certs"
                        };
                        format!("sealed into {table}; valid until {until}\n")
                    }
                })
            })?;
        }
        Cmd::Release { cmd } => {
            let e = env_of(&cfg, &env)?;
            match cmd {
                ReleaseCmd::Prepare {
                    tag,
                    floor,
                    min_from,
                    approvers_min,
                } => release::prepare(&tag, &floor, &min_from, approvers_min, yes)?,
                ReleaseCmd::AllowDowngrade {
                    version,
                    out: file,
                    dev,
                    passphrase_stdin,
                } => {
                    let _ = &e;
                    let kid = release::allow_downgrade(
                        &version,
                        &file,
                        dev,
                        passphrase_of(passphrase_stdin),
                    )?;
                    let a = done(
                        "release allow-downgrade",
                        format!(
                            "{version}: permission signed with key {kid}, in {}",
                            file.display()
                        ),
                        json!({ "version": version, "key_id": kid, "file": file }),
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                ReleaseCmd::OfflineSign {
                    manifest,
                    downgrade,
                    key,
                    out: file,
                    passphrase_stdin,
                } => {
                    let bytes = match &manifest {
                        Some(p) => {
                            std::fs::read(p).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?
                        }
                        None => Vec::new(),
                    };
                    let ask = match &downgrade {
                        Some(version) => relkey::OfflineAsk::Downgrade(version),
                        None => relkey::OfflineAsk::Manifest(&bytes),
                    };
                    anyhow::ensure!(
                        !look::entry(&file)?,
                        "{} exists: a signature is never written over",
                        file.display()
                    );
                    for line in relkey::offline_words(&ask)? {
                        errln!("{line}");
                    }
                    let (kid, line) =
                        relkey::offline_sign(&ask, &key, passphrase_of(passphrase_stdin))?;
                    std::fs::write(&file, &line)?;
                    let a = done(
                        "release offline-sign",
                        format!("signed with key {kid}, in {}", file.display()),
                        json!({ "key_id": kid, "file": file }),
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                ReleaseCmd::Key { cmd } => {
                    let state = dev::state_dir();
                    match cmd {
                        ReleaseKeyCmd::New {
                            dev,
                            share_b,
                            share_c,
                            offline_export,
                            passphrase_stdin,
                            dry_run,
                        } => {
                            let a = relkey::key_new(
                                &state,
                                relkey::NewOpts {
                                    dev,
                                    share_b: share_b.unwrap_or_default(),
                                    share_c,
                                    offline_export,
                                    pass: passphrase_of(passphrase_stdin),
                                    passphrases: None,
                                    dry_run,
                                },
                            )?;
                            out::emit(&a, |a| action_text(a, out::done_line))?;
                        }
                        ReleaseKeyCmd::Import {
                            dev,
                            shares,
                            export,
                            share_b,
                            share_c,
                            passphrase_stdin,
                            dry_run,
                        } => {
                            let a = relkey::key_import(
                                &state,
                                relkey::ImportOpts {
                                    dev,
                                    shares,
                                    export,
                                    share_b,
                                    share_c,
                                    pass: passphrase_of(passphrase_stdin),
                                    dry_run,
                                },
                            )
                            .await?;
                            out::emit(&a, |a| action_text(a, out::done_line))?;
                        }
                        ReleaseKeyCmd::Forget { dry_run } => {
                            let plan = relkey::key_forget(true)?;
                            if !dry_run && !yes {
                                return Err(out::err(
                                    out::NEEDS_CONFIRMATION,
                                    format!("{}: add --yes", plan.summary),
                                ));
                            }
                            let a = relkey::key_forget(dry_run)?;
                            out::emit(&a, |a| action_text(a, out::done_line))?;
                        }
                        ReleaseKeyCmd::Status => {
                            let d = relkey::status(&state);
                            let text = serde_json::to_string_pretty(&d)? + "\n";
                            out::emit(&d, |_| text)?;
                        }
                    }
                }
            }
        }
        Cmd::Image { cmd } => {
            let e = env_of(&cfg, &env)?;
            match cmd {
                ImageCmd::Reproduce {
                    image_slug,
                    version,
                } => {
                    let d = image::reproduce(&image_slug, &version)?;
                    let ok = d["reproduced"].as_bool().unwrap_or(false);
                    let text = format!(
                        "{image_slug} {version}: {}\n",
                        if ok {
                            "the local build reproduced CI's bytes".to_string()
                        } else {
                            format!(
                                "NOT reproduced: {}",
                                d["differences"].as_str().unwrap_or("")
                            )
                        }
                    );
                    out::emit(&d, |_| text)?;
                    if !ok {
                        return Ok(1);
                    }
                }
                cmd => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    match cmd {
                        ImageCmd::Reproduce { .. } => {}
                        ImageCmd::List => {
                            let d = image::list_doc(&ctl).await?;
                            out::emit(&d, |d| {
                                let mut t: String = d
                                    .images
                                    .iter()
                                    .map(|i| {
                                        format!(
                                            "{:<20} {:<12} {:<6} {:<9} {} approval(s)\n",
                                            i.image_slug, i.version, i.arch, i.state, i.approvals
                                        )
                                    })
                                    .collect();
                                if let Some(p) = &d.prepared {
                                    t.push_str(&format!(
                                        "prepared here: {} {} (reproduced: {}, signed: {}, uploaded: {})\n",
                                        p.image_slug,
                                        p.version,
                                        p.reproduced.map_or("not yet", |r| if r { "yes" } else { "NO" }),
                                        p.signed,
                                        p.uploaded
                                    ));
                                }
                                t
                            })?;
                        }
                        ImageCmd::ImportCi {
                            image_slug,
                            version,
                            run,
                            dir,
                        } => {
                            let d = image::import_ci(
                                &ctl,
                                run.as_deref(),
                                dir.as_deref(),
                                &image_slug,
                                &version,
                            )
                            .await?;
                            let ok = d.ok;
                            out::emit(&d, |d| {
                                d.checks
                                    .iter()
                                    .map(|c| {
                                        format!(
                                            "{} {:<58} {}\n",
                                            if c.ok { "ok  " } else { "FAIL" },
                                            c.name,
                                            c.detail
                                        )
                                    })
                                    .collect()
                            })?;
                            if !ok {
                                return Ok(1);
                            }
                        }
                        ImageCmd::Sign {
                            image_slug,
                            version,
                            dev,
                            signature,
                            passphrase_stdin,
                            dry_run,
                        } => {
                            let a = image::sign(
                                &ctl,
                                &image_slug,
                                &version,
                                dev,
                                passphrase_of(passphrase_stdin),
                                signature.as_deref(),
                                dry_run,
                            )
                            .await?;
                            out::emit(&a, |a| action_text(a, out::done_line))?;
                        }
                        ImageCmd::Upload {
                            image_slug,
                            version,
                            dry_run,
                        } => {
                            live_guard_unless(&cfg, dry_run, &e, yes).await?;
                            let a = image::upload(&ctl, &image_slug, &version, dry_run).await?;
                            out::emit(&a, |a| action_text(a, out::done_line))?;
                        }
                        ImageCmd::Verify {
                            image_slug,
                            version,
                            dry_run,
                        } => {
                            let a = image::verify(&ctl, &image_slug, &version, dry_run).await?;
                            out::emit(&a, |a| action_text(a, out::done_line))?;
                        }
                        ImageCmd::Activate {
                            image_slug,
                            version,
                            approval,
                            ask_phone,
                            confirm,
                            dry_run,
                        } => {
                            live_guard_unless(&cfg, dry_run, &e, yes).await?;
                            // the phone is asked only for a run that would go ahead: a plan, or
                            // a version not confirmed, is answered before anyone is bothered
                            let approval = if ask_phone && !dry_run && confirm == version {
                                let rows = approvers::lists(&ctl).await?;
                                Some(image::ask_phone(&rows, &image_slug, &version).await?)
                            } else {
                                approval
                            };
                            let a = image::activate(
                                &ctl,
                                &image_slug,
                                &version,
                                approval.as_deref(),
                                &confirm,
                                dry_run,
                            )
                            .await?;
                            out::emit(&a, |a| action_text(a, out::done_line))?;
                        }
                        ImageCmd::Push {
                            image_slug,
                            version,
                            node,
                            approval,
                            ask_phone,
                            dry_run,
                        } => {
                            live_guard_unless(&cfg, dry_run, &e, yes).await?;
                            let ops = ops_for(&cfg, &e).await?;
                            // during an outage the lists come from the last read beside the image
                            let approval = if ask_phone && !dry_run {
                                let rows = match approvers::lists(&ops.ctl).await {
                                    Ok(rows) => rows,
                                    Err(_) => image::cached_lists(&image_slug, &version)?,
                                };
                                Some(image::ask_phone(&rows, &image_slug, &version).await?)
                            } else {
                                approval
                            };
                            let a = image::push(
                                &ops,
                                &image_slug,
                                &version,
                                &node,
                                approval.as_deref(),
                                dry_run,
                            )
                            .await?;
                            out::emit(&a, |a| action_text(a, out::done_line))?;
                        }
                        ImageCmd::Media {
                            image_slug,
                            version,
                            iso,
                            disk,
                        } => {
                            let what = match (iso, disk) {
                                (true, false) => "iso",
                                (false, true) => "disk",
                                _ => return Err(out::err(out::USAGE, "one of --iso or --disk")),
                            };
                            let image =
                                image::checked(&ctl, &image_slug, &version, image::Wanted::File)
                                    .await?;
                            let path = image::media(&ctl, &image, what).await?;
                            let text = format!("{}\n", path.display());
                            out::emit(
                                &json!({ "image_slug": image_slug, "version": version, "media": what, "path": path }),
                                |_| text,
                            )?;
                        }
                        ImageCmd::Retire {
                            image_slug,
                            version,
                            dry_run,
                        } => {
                            live_guard_unless(&cfg, dry_run, &e, yes).await?;
                            let a = image::retire(&ctl, &image_slug, &version, dry_run).await?;
                            out::emit(&a, |a| action_text(a, out::done_line))?;
                        }
                        ImageCmd::Gc { apply } => {
                            if apply {
                                live_guard(&cfg, &e, yes).await?;
                            }
                            let a = image::gc(&ctl, apply).await?;
                            out::emit(&a, |a| action_text(a, out::done_line))?;
                        }
                    }
                }
            }
        }
        Cmd::Pair { cmd, name } => match cmd {
            None => {
                let v = approvers::pair_here(name.as_deref()).await?;
                let text = format!(
                    "paired with \"{}\" ({}). It approves nothing until `azctl approvers add {}`.\n",
                    v.name, v.platform, v.device_id
                );
                out::emit(&v, |_| text)?;
            }
            Some(PairCmd::List) => {
                let e = env_of(&cfg, &env)?;
                let ctl = ctl_for(&cfg, &e).await?;
                let d = approvers::approvers(&ctl).await?;
                let text = paired_text(&d.paired);
                out::emit(&d.paired, |_| text)?;
            }
            Some(PairCmd::Forget { device_id }) => {
                if !approvers::forget(&device_id)? {
                    return Err(out::err(
                        out::NOT_FOUND,
                        format!("{device_id} is not paired with this computer"),
                    ));
                }
                let a = done(
                    "pair forget",
                    format!("{device_id} no longer gets in (the approver list is unchanged)"),
                    json!({ "device_id": device_id }),
                );
                out::emit(&a, |a| format!("{}\n", a.summary))?;
            }
        },
        Cmd::OperatorCard { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            let text = |doc: &operator_card::CardDoc| {
                format!(
                    "{} (card number {})\ntoken server: {}\nfingerprint: {}\nlink: {}\n",
                    doc.name, doc.serial, doc.token_server, doc.fingerprint, doc.link
                )
            };
            match cmd.unwrap_or(OperatorCardCmd::Show { out: None }) {
                OperatorCardCmd::Show { out: file } => {
                    let doc = operator_card::stored(&ctl, &e).await?.ok_or_else(|| {
                        out::err(
                            out::NOT_CONFIGURED,
                            "no operator card is published: `azctl operator-card publish --name <name> --token-server <address>`",
                        )
                    })?;
                    if let Some(file) = file {
                        std::fs::write(&file, &doc.text)
                            .map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))?;
                    }
                    out::emit(&doc, text)?;
                }
                OperatorCardCmd::Publish {
                    name,
                    token_server,
                    hosts,
                    contact,
                } => {
                    let dev = if env::Env::of(&e).is_dev() {
                        dev::load_dev().ok().map(|d| d.token_url)
                    } else {
                        None
                    };
                    let token_server = token_server.or(dev).ok_or_else(|| {
                        out::err(
                            out::REFUSED,
                            "which token server? --token-server https://token.example.com",
                        )
                    })?;
                    let words = operator_card::Words {
                        name,
                        token_server,
                        hosts,
                        contact,
                    };
                    if !config::confirm(
                        &format!(
                            "publish the card of {:?} for {}?",
                            words.name, words.token_server
                        ),
                        yes,
                    )? {
                        anyhow::bail!("cancelled");
                    }
                    let (doc, _new_key) = operator_card::publish(&ctl, &e, &words).await?;
                    out::emit(&doc, text)?;
                }
            }
        }
        Cmd::Approvers { cmd } => {
            let e = env_of(&cfg, &env)?;
            match cmd.unwrap_or(ApproversCmd::List) {
                ApproversCmd::List => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    let d = approvers::approvers(&ctl).await?;
                    out::emit(&d, approvers_text)?;
                }
                ApproversCmd::SignNext {
                    doc,
                    key,
                    out: file,
                    passphrase_stdin,
                } => {
                    let text = std::fs::read_to_string(&doc)?;
                    // what is signed, before the passphrase is asked for
                    for line in approvers::list_words(&text).map_err(|e| out::err(out::USAGE, e))? {
                        errln!("{line}");
                    }
                    let line = approvers::sign_next(&text, &key, passphrase_of(passphrase_stdin))?;
                    if let Some(f) = &file {
                        std::fs::write(f, &line)?;
                    }
                    let shown = match &file {
                        Some(f) => format!("the next key's signature is in {}\n", f.display()),
                        None => line.clone(),
                    };
                    out::emit(&json!({ "line": line, "file": file }), |_| shown)?;
                }
                cmd => {
                    let (edit, cosign) = match cmd {
                        ApproversCmd::Add { device_id, cosign } => (
                            approvers::ApproverEdit::Add(paired_record(&device_id)?),
                            cosign,
                        ),
                        ApproversCmd::Remove { device_id, cosign } => {
                            (approvers::ApproverEdit::Remove(device_id), cosign)
                        }
                        ApproversCmd::Replace {
                            remove,
                            add,
                            cosign,
                        } => (
                            approvers::ApproverEdit::Replace {
                                remove,
                                add: paired_record(&add)?,
                            },
                            cosign,
                        ),
                        ApproversCmd::List | ApproversCmd::SignNext { .. } => return Ok(0),
                    };
                    live_guard(&cfg, &e, yes).await?;
                    let ctl = ctl_for(&cfg, &e).await?;
                    let o = approvers::change(&ctl, &e, &edit, cosign_of(cosign)?).await?;
                    out::emit(&o, approver_outcome_text)?;
                }
            }
        }
        Cmd::Rollout { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                RolloutCmd::Start {
                    version,
                    block,
                    dry_run,
                    wait_secs,
                    soak_secs,
                    no_wait,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    // under the lease its row names, taken by the admission before this arm ran
                    // (a plan holds none)
                    let a = release::rollout_held(
                        &ctl,
                        &version,
                        block.as_deref(),
                        dry_run,
                        yes,
                        (!no_wait).then_some((wait_secs, soak_secs)),
                        admitted.op(),
                    )
                    .await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            if a.result["complete"].as_bool().unwrap_or(false) {
                                format!("rollout of {version} complete\n")
                            } else {
                                String::new()
                            }
                        })
                    })?;
                }
                RolloutCmd::Halt { reason, dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = release::halt_action(&ctl, &reason, dry_run).await?;
                    out::emit(&a, |a| {
                        action_text(a, |_| format!("rollouts halted: {reason}\n"))
                    })?;
                }
                RolloutCmd::Resume { dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = release::resume_action(&ctl, dry_run).await?;
                    out::emit(&a, |a| action_text(a, |_| "rollouts resumed\n".into()))?;
                }
                RolloutCmd::Status => {
                    let d = release::status_doc(&ctl).await?;
                    out::emit(&d, release::status_text)?;
                }
            }
        }
        Cmd::Rollback {
            version,
            block,
            dry_run,
            permission,
        } => {
            let e = env_of(&cfg, &env)?;
            live_guard_unless(&cfg, dry_run, &e, yes).await?;
            let ops = ops_for(&cfg, &e).await?;
            let permission = match permission {
                Some(p) => Some(
                    std::fs::read_to_string(&p)
                        .map_err(|err| anyhow::anyhow!("{}: {err}", p.display()))?,
                ),
                None => None,
            };
            let a = release::rollback(
                &ops,
                &version,
                block.as_deref(),
                permission.as_deref(),
                dry_run,
                yes,
            )
            .await?;
            out::emit(&a, |a| action_text(a, out::done_line))?;
        }
        Cmd::Incident { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                IncidentCmd::Drive { id } => {
                    let d = incident::drive_doc(&ctl, &id).await?;
                    out::emit(&d, incident::drive_text)?;
                }
                IncidentCmd::List { days } => {
                    let d = incident::list_doc(&ctl, days).await?;
                    out::emit(&d, incident::list_text)?;
                }
            }
        }
        Cmd::Link { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                LinkCmd::Block {
                    link_id,
                    account: Some(account),
                    dry_run,
                    ..
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let does = account_order::about_link(&link_id, account_order::LinkIs::Blocked)?;
                    let a = account_order::give(&ctl, &e, account, does, yes, dry_run).await?;
                    out::emit(&a, |a| action_text(a, account_order::text))?;
                }
                LinkCmd::Unblock {
                    link_id,
                    account: Some(account),
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let does = account_order::about_link(&link_id, account_order::LinkIs::Open)?;
                    let a = account_order::give(&ctl, &e, account, does, yes, dry_run).await?;
                    out::emit(&a, |a| action_text(a, account_order::text))?;
                }
                LinkCmd::Block {
                    link_id,
                    account: None,
                    reason,
                    report,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    if !dry_run
                        && !config::confirm(
                            &format!("block public link {link_id} for every node?"),
                            yes,
                        )?
                    {
                        return Ok(1);
                    }
                    let a = incident::link_block(&ctl, &link_id, &reason, report, dry_run).await?;
                    out::emit(&a, |a| {
                        action_text(a, |_| {
                            format!("link {link_id} blocked (nodes refuse it on their next poll)\n")
                        })
                    })?;
                }
                LinkCmd::Unblock {
                    link_id,
                    account: None,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = incident::link_unblock(&ctl, &link_id, dry_run).await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!(
                                "{} block(s) on {link_id} lifted\n",
                                a.result["lifted"].as_i64().unwrap_or(0)
                            )
                        })
                    })?;
                }
                LinkCmd::List => {
                    let d = incident::link_blocks_doc(&ctl).await?;
                    out::emit(&d, incident::link_blocks_text)?;
                }
            }
        }
        Cmd::Offsite { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ops = ops_for(&cfg, &e).await?;
            match cmd {
                OffsiteCmd::Status { node } => {
                    let v = offsite::status(&ops, &node).await?;
                    out::emit(&v, offsite::status_text)?;
                }
                OffsiteCmd::Repair {
                    node,
                    bucket,
                    key,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let mut a = offsite::repair_action(&node, &bucket, &key, dry_run);
                    if !dry_run {
                        a.finish(offsite::repair(&ops, &node, &bucket, &key).await?);
                    }
                    out::emit(&a, |a| {
                        action_text(a, |a| format!("{}: {}\n", a.summary, a.result))
                    })?;
                }
                OffsiteCmd::Restore { node, wait } => {
                    live_guard(&cfg, &e, yes).await?;
                    // with --wait, the devices of every restored bucket take its older index as
                    // this restore (V3)
                    // under the lease its row names, taken by the admission before this arm ran
                    if wait {
                        let r = offsite::restore_announced_under(
                            &ops,
                            &node,
                            azlin_proto::units::UnixSecs::new(azinit::util::now()),
                            admitted.held()?,
                        )
                        .await?;
                        // a failed restore, or one with objects not written back, is a finding
                        let whole = r.restore.passes().is_ok();
                        out::emit(&r, |r| {
                            format!(
                                "restore {}\nannounced {} buckets\n",
                                offsite::restore_text(&r.restore),
                                r.announced()
                            )
                        })?;
                        return Ok(finding(whole));
                    }
                    let st = offsite::restore_under(&ops, &node, false, admitted.held()?).await?;
                    out::emit(&st, |st| format!("restore {}\n", offsite::restore_text(st)))?;
                }
                OffsiteCmd::Announce {
                    bucket,
                    node,
                    as_of,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let at = match as_of.as_deref() {
                        None => None,
                        Some(s) => Some(as_of_secs(s).ok_or_else(|| {
                            out::err(
                                out::USAGE,
                                format!("--as-of {s}: RFC 3339 or unix seconds (not milliseconds)"),
                            )
                        })?),
                    };
                    let mut buckets: Vec<(String, Option<i64>)> =
                        bucket.into_iter().map(|b| (b, at)).collect();
                    if let Some(n) = &node {
                        for (b, _) in offsite::block_buckets(&ops, n).await? {
                            if !buckets.iter().any(|(have, _)| *have == b) {
                                buckets.push((b, at));
                            }
                        }
                    }
                    if buckets.is_empty() {
                        return Err(out::err(out::USAGE, "name a --bucket or a --node"));
                    }
                    let v = if dry_run {
                        json!({ "dry_run": true, "buckets": buckets.iter().map(|(b, _)| b).collect::<Vec<_>>() })
                    } else {
                        let t = azinit::util::now();
                        json!({ "announced": offsite::announce(&ops.ctl, &buckets, azlin_proto::announce::KIND_OFFSITE, t).await? })
                    };
                    out::emit(&v, |v| format!("{v}\n"))?;
                }
            }
        }
        Cmd::Backup { cmd } => {
            let e = env_of(&cfg, &env)?;
            // the local environment encrypts and opens its exports with its own throwaway repo
            // and test identity, never the operator's
            if env::Env::of(&e).is_dev() {
                dev::dev_secret_env_public();
            }
            match cmd {
                BackupCmd::Export {
                    out: file,
                    dir,
                    offsite: upload,
                    to,
                } => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    let o = backup::ExportTo {
                        out: file,
                        dir,
                        offsite: upload,
                        to,
                    };
                    let d = backup::export_to(&cfg, &e, &ctl, o, azinit::util::now()).await?;
                    out::emit(&d, |d| {
                        let deleted = |names: &[String], place: &str| {
                            if names.is_empty() {
                                String::new()
                            } else {
                                format!("; {} older export(s) deleted {place}", names.len())
                            }
                        };
                        format!(
                            "{}: {} tables, {} rows, {} bytes{}{}{}\n",
                            d.file,
                            d.tables,
                            d.rows,
                            d.size.get(),
                            d.offsite
                                .as_deref()
                                .map(|u| format!(", copied to {u}"))
                                .unwrap_or_default(),
                            deleted(&d.pruned, "here"),
                            deleted(&d.pruned_offsite, "off site")
                        )
                    })?;
                }
                BackupCmd::Schedule { dry_run } => {
                    let a = backup::schedule(&cfg, &e, dry_run)?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!(
                                "written; load it with: {}\n",
                                a.result["load"].as_str().unwrap_or("")
                            )
                        })
                    })?;
                }
                BackupCmd::Drill { from } => {
                    let data = std::fs::read(&from)
                        .map_err(|err| anyhow::anyhow!("{}: {err}", from.display()))?;
                    let ex = backup::open(&secrets::decrypt(&data)?)?;
                    let rep = backup::drill(&ex)?;
                    out::emit(&rep, |r| {
                        let mut s = format!(
                            "export of {} made {}: {}\n",
                            r.export_env,
                            azlin_proto::time::ymd(r.made_at),
                            if r.ok { "restores" } else { "DOES NOT RESTORE" }
                        );
                        for t in &r.tables {
                            s.push_str(&format!(
                                "  {:<28} {:>8} rows {}\n",
                                t.name,
                                t.rows,
                                if t.matches { "ok" } else { "MISMATCH" }
                            ));
                        }
                        for d in &r.dangling {
                            s.push_str(&format!("  names a row it does not have: {d}\n"));
                        }
                        s
                    })?;
                    return Ok(finding(rep.ok));
                }
                BackupCmd::Restore {
                    from,
                    into_env,
                    force,
                    maker,
                    token_master_lost,
                } => {
                    let into_env = checked_env(into_env)?;
                    // asked in live; the audit row comes after the restore (X-DELTA-OPS-CMD-7)
                    command_spec::ask_live_for(&into_env, yes)?;
                    let data = std::fs::read(&from)
                        .map_err(|err| anyhow::anyhow!("{}: {err}", from.display()))?;
                    let ex =
                        backup::open(&secrets::decrypt(&data)?)?.for_restore(maker.as_deref())?;
                    // a new, empty database is what a disaster restore goes into: it has no tables
                    // yet, which the plain gate would refuse
                    let ctl = ctl_for_apply(&cfg, &into_env).await?;
                    let detail = backup::restore_detail(&from, &ex);
                    let old_master = if token_master_lost {
                        backup::OldMaster::Lost
                    } else {
                        backup::OldMaster::Needed
                    };
                    // under the lease its row names in the database it goes into, taken by the
                    // admission before this arm ran (none while that database has no schema)
                    let (written, warning) = backup::restore_recorded_held(
                        &ctl,
                        &ex,
                        force,
                        old_master,
                        &detail,
                        admitted.op(),
                    )
                    .await?;
                    if let Some(w) = &warning {
                        errln!("warning: {w}");
                    }
                    let doc =
                        json!({ "into_env": into_env, "rows": written, "tables": ex.tables.len() });
                    out::emit(&doc, |d| {
                        format!("{} rows into {}\n", d["rows"], d["into_env"])
                    })?;
                }
            }
        }
        Cmd::Kit {
            cmd: kit::command::KitCmd::Make { args },
        } => {
            let e = env_of(&cfg, &env)?;
            kit::command::make_sheet(&cfg, &e, args).await?;
        }
        Cmd::Kit {
            cmd: kit::command::KitCmd::Check,
        } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            let found = kit::command::check_sheet(&cfg, &ctl).await?;
            out::emit(&found, kit::command::checked_text)?;
            return Ok(finding(found.fits()));
        }
        Cmd::Kit {
            cmd: kit::command::KitCmd::Restore { args },
        } => {
            let e = env_of(&cfg, &env)?;
            // the database is new and empty, so it has no tables that could be asked for their version
            let ctl = ctl_for_apply(&cfg, &e).await?;
            let a = kit::command::restore(&ctl, &args, admitted.op(), yes).await?;
            out::emit(&a, |a| action_text(a, kit::command::restored_text))?;
        }
        Cmd::Overflow { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                OverflowCmd::Up {
                    name,
                    layout,
                    endpoint,
                    bucket,
                    access_key,
                    secret_key,
                    storage,
                    provider,
                    server_type,
                    location,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = overflow::up(
                        &cfg,
                        &e,
                        &ctl,
                        overflow::UpOpts {
                            name,
                            layout,
                            endpoint,
                            bucket,
                            access_key,
                            secret_key,
                            storage,
                            provider,
                            server_type,
                            location,
                            dry_run,
                            yes,
                        },
                    )
                    .await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                OverflowCmd::Drill {
                    block,
                    objects,
                    size,
                } => {
                    let d = overflow::drill(
                        &ctl,
                        overflow::DrillOpts {
                            block,
                            objects,
                            size,
                        },
                    )
                    .await?;
                    out::emit(&d, overflow::drill_text)?;
                    return Ok(finding(d.ok));
                }
            }
        }
        Cmd::Canary {
            bucket,
            objects,
            sample,
            retention,
            interval,
            repeat,
            report,
        } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            if report {
                let rows = canary::recent(&ctl).await?;
                out::emit(&rows, |rows| {
                    rows.iter()
                        .map(|r| {
                            format!(
                                "{} {} ok={} written={} read={} lost={} wrong={} unreadable={} {}\n",
                                r.get("at").map(String::as_str).unwrap_or(""),
                                r.get("bucket").map(String::as_str).unwrap_or(""),
                                r.get("ok").map(String::as_str).unwrap_or(""),
                                r.get("written").map(String::as_str).unwrap_or(""),
                                r.get("verified").map(String::as_str).unwrap_or(""),
                                r.get("lost").map(String::as_str).unwrap_or(""),
                                r.get("wrong").map(String::as_str).unwrap_or(""),
                                r.get("unreadable").map(String::as_str).unwrap_or(""),
                                r.get("detail").map(String::as_str).unwrap_or("")
                            )
                        })
                        .collect()
                })?;
                return Ok(0);
            }
            let o = canary::CanaryOpts {
                bucket,
                objects,
                retention: azlin_proto::time::parse_duration_secs(&retention)
                    .ok_or_else(|| anyhow::anyhow!("--retention: {retention} is not a duration"))?,
                sample,
            };
            let pause = azlin_proto::time::parse_duration_secs(&interval)
                .map(azlin_proto::units::Secs::to_i64)
                .ok_or_else(|| anyhow::anyhow!("--interval: {interval} is not a duration"))?;
            let mut previous: Vec<String> = Vec::new();
            let mut failures = 0u32;
            loop {
                let round = match canary::run_round(&ctl, &o, &previous).await {
                    Ok((round, fresh)) => {
                        failures = 0;
                        previous = fresh;
                        round
                    }
                    Err(e) if repeat => {
                        failures += 1;
                        let wait = out::loop_failed("canary", failures, e)?;
                        if crate::ctx::sleep(wait).await {
                            return Ok(crate::ctx::CANCELLED);
                        }
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                // a round that cannot be recorded is still shown; the watcher then sees the
                // canary as stalled, which is the alert for a canary that cannot report
                if let Err(e) = canary::record(&ctl, &round).await {
                    errln!("canary: {e:#}");
                }
                if repeat {
                    if out::json() {
                        out::line(&round)?;
                    } else {
                        out_text!("{}", canary::text(&round));
                    }
                } else {
                    out::emit(&round, canary::text)?;
                    return Ok(finding(round.ok));
                }
                // a cancelled loop ends between rounds
                let next = std::time::Duration::from_secs(u64::try_from(pause).unwrap_or(600));
                if crate::ctx::sleep(next).await {
                    return Ok(crate::ctx::CANCELLED);
                }
            }
        }
        Cmd::Verify {
            bucket,
            records,
            rate,
            limit,
            repeat,
        } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            let o = verify::VerifyOpts {
                bucket,
                records,
                rate_bytes: control::parse_size(&rate)?,
                limit,
            };
            let mut failures = 0u32;
            loop {
                let rep = match verify::run(&ctl, &o).await {
                    Ok(rep) => {
                        failures = 0;
                        rep
                    }
                    Err(e) if repeat => {
                        failures += 1;
                        let wait = out::loop_failed("verify", failures, e)?;
                        if crate::ctx::sleep(wait).await {
                            return Ok(crate::ctx::CANCELLED);
                        }
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                if repeat {
                    if out::json() {
                        out::line(&rep)?;
                    } else {
                        out_text!("{}", verify::text(&rep));
                    }
                } else {
                    out::emit(&rep, verify::text)?;
                    return Ok(finding(rep.ok));
                }
                if crate::ctx::sleep(std::time::Duration::from_secs(60)).await {
                    return Ok(crate::ctx::CANCELLED);
                }
            }
        }
        Cmd::Trial { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                TrialCmd::Report => {
                    let d = trial::report(&ctl).await?;
                    out::emit(&d, trial::report_text)?;
                }
            }
        }
        Cmd::Voucher { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                VoucherCmd::List => {
                    let d = voucher::list(&ctl).await?;
                    out::emit(&d, voucher::list_text)?;
                }
                VoucherCmd::Issue {
                    tier,
                    months,
                    value,
                    count,
                    channel,
                    pdf,
                } => {
                    live_guard(&cfg, &e, yes).await?;
                    let r = voucher::issue(
                        &ctl,
                        voucher::IssueOpts {
                            tier,
                            months,
                            value_cents: value,
                            count,
                            channel,
                            pdf,
                        },
                    )
                    .await?;
                    // the vouchers' one showing: the codes are what the command is for
                    let doc = json!({"codes": r.codes, "pdf": r.pdf, "warnings": r.warnings});
                    out::emit(&doc, |_| {
                        let mut t = format!("{} voucher(s) issued (shown once):\n", r.codes.len());
                        for c in &r.codes {
                            t.push_str(&format!("  {c}\n"));
                        }
                        if let Some(p) = &r.pdf {
                            t.push_str(&format!("PDF: {p}\n"));
                        }
                        for w in &r.warnings {
                            t.push_str(&format!("warning: {w}\n"));
                        }
                        t
                    })?;
                }
            }
        }
        Cmd::Jwt {
            access,
            expires,
            sub,
            dev: use_dev,
            public_pem,
        } => {
            no_secret_documents("jwt")?;
            let e = if use_dev {
                dev::DEV_ENV.to_string()
            } else {
                env_of(&cfg, &env)?
            };
            if use_dev {
                dev::dev_secret_env_public();
            }
            let seed = control::jwt_seed(&e)
                .ok_or_else(|| anyhow::anyhow!("no jwt-seed for env {e}: run `azctl init`"))?;
            if public_pem {
                out_text!("{}", control::jwt_public_pem(&seed));
                return Ok(0);
            }
            let secs = azlin_proto::time::parse_duration_secs(&expires)
                .map(azlin_proto::units::Secs::to_i64)
                .ok_or_else(|| anyhow::anyhow!("bad duration"))?;
            let exp = azinit::util::now() + secs;
            let jwt = control::mint_jwt(&seed, &access, exp, sub.as_deref())?;
            outln!("{jwt}");
        }
        Cmd::Status { block } => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            let d = ops.status_report(block.as_deref()).await?;
            out::emit(&d, ops::status_text)?;
        }
        Cmd::Logs {
            follow,
            node,
            level,
            since,
            raw,
        } => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            if follow {
                ops.logs_follow(node.as_deref(), level.as_deref(), &since)
                    .await?;
            } else {
                let d = ops
                    .logs_doc(node.as_deref(), level.as_deref(), &since, raw)
                    .await?;
                out::emit(&d, ops::logs_text)?;
            }
        }
        Cmd::Report { discord } => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            let d = ops.report(discord).await?;
            out::emit(&d, ops::report_text)?;
        }
        Cmd::Disks => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            let d = ops.disks_doc().await?;
            out::emit(&d, ops::disks_text)?;
        }
        Cmd::Site { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ops = ops_for(&cfg, &e).await?;
            match cmd {
                SiteCmd::Create {
                    name,
                    provider,
                    location,
                    profile,
                    weight,
                    notes,
                } => {
                    let s = sites::create(
                        &ops.ctl,
                        &name,
                        &provider,
                        location.as_deref(),
                        &profile,
                        weight,
                        notes.as_deref(),
                    )
                    .await?;
                    let text = format!(
                        "site {} ({}, {}) profile {} weight {}\n",
                        s.name,
                        s.provider,
                        s.location.clone().unwrap_or_else(|| "-".into()),
                        s.profile,
                        s.weight
                    );
                    out::emit(&json!({ "site": s }), |_| text)?;
                }
                SiteCmd::List => {
                    let all = sites::sites(&ops.ctl).await?;
                    out::emit(&json!({ "sites": all }), |_| {
                        let mut t = String::new();
                        if all.is_empty() {
                            t.push_str("no sites\n");
                        }
                        for s in &all {
                            t.push_str(&format!(
                                "{:<14} {:<13} {:<8} profile {:<22} weight {:>4}  {}\n",
                                s.name,
                                s.provider,
                                s.location.clone().unwrap_or_else(|| "-".into()),
                                s.profile,
                                s.weight,
                                if s.draining { "DRAINING" } else { "placing" }
                            ));
                        }
                        t
                    })?;
                }
                SiteCmd::Status => out::emit_text(&sites::status_text(&ops).await?)?,
                SiteCmd::Set {
                    name,
                    weight,
                    profile,
                    provider,
                    location,
                    notes,
                } => {
                    live_guard(&cfg, &e, yes).await?;
                    let s = sites::set(
                        &ops.ctl,
                        &name,
                        weight,
                        profile.as_deref(),
                        provider.as_deref(),
                        location.as_deref(),
                        notes.as_deref(),
                    )
                    .await?;
                    let text = format!(
                        "site {} profile {} weight {}\n",
                        s.name, s.profile, s.weight
                    );
                    out::emit(&json!({ "site": s }), |_| text)?;
                }
                SiteCmd::Prefer {
                    name,
                    weight,
                    others,
                } => {
                    live_guard(&cfg, &e, yes).await?;
                    let all = sites::prefer(&ops.ctl, &name, weight, others).await?;
                    out::emit(&json!({ "sites": all }), |_| {
                        let mut t = String::new();
                        for s in &all {
                            t.push_str(&format!(
                                "{:<14} weight {:>4}{}\n",
                                s.name,
                                s.weight,
                                if s.name == name { "  <- preferred" } else { "" }
                            ));
                        }
                        t
                    })?;
                }
                SiteCmd::Drain {
                    name,
                    do_move,
                    finish,
                    dry_run,
                } => {
                    // the command table asks in live before this arm runs (a plan asks nothing), and
                    // takes the lease its row names (a plan holds none)
                    let a = sites::drain_held(
                        &ops,
                        &name,
                        do_move,
                        finish,
                        sites::drain_is_plan(do_move, finish, dry_run),
                        yes,
                        admitted.op(),
                    )
                    .await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!(
                                "site {name} drains: {} moved, {} old cop(ies) finished\n",
                                a.result["moved"].as_array().map_or(0, Vec::len),
                                a.result["finished"].as_array().map_or(0, Vec::len)
                            )
                        })
                    })?;
                }
                SiteCmd::Undrain { name } => {
                    live_guard(&cfg, &e, yes).await?;
                    sites::set_draining(&ops.ctl, &name, false).await?;
                    let a = done(
                        "site undrain",
                        format!("site {name} takes new buckets again"),
                        json!({ "site": name }),
                    );
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
            }
        }
        Cmd::Disk { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ops = ops_for(&cfg, &e).await?;
            match cmd {
                DiskCmd::Status { node } => {
                    let d = sites::disk_status_doc(&ops, &node).await?;
                    out::emit(&d, sites::disk_status_text)?;
                }
                DiskCmd::Life { node } => {
                    let d = disklife::life(&ops, &e, node.as_deref()).await?;
                    out::emit(&d, disklife::life_text)?;
                }
                DiskCmd::Burnin {
                    node,
                    disk,
                    confirm,
                    format,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = if format {
                        disklife::burnin_blank(&ops, &e, &node, &disk, confirm, dry_run).await?
                    } else {
                        disklife::burnin(&ops, &e, &node, &disk, confirm, dry_run).await?
                    };
                    out::emit(&a, |a| a.text())?;
                }
                DiskCmd::BurninAbort {
                    node,
                    disk,
                    dry_run,
                } => {
                    let a = disklife::burnin_abort(&ops, &e, &node, &disk, yes, dry_run).await?;
                    out::emit(&a, |a| a.text())?;
                }
                DiskCmd::Evacuate {
                    node,
                    disk,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = sites::disk_evacuate(&ops, &node, &disk, yes, dry_run).await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!("{}\n", a.result["reply"].as_str().unwrap_or("evacuating"))
                        })
                    })?;
                }
                DiskCmd::Rebalance { node, dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = sites::disk_rebalance(&ops, &node, dry_run).await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!("{}\n", a.result["reply"].as_str().unwrap_or("rebalancing"))
                        })
                    })?;
                }
                DiskCmd::Rescan { node } => {
                    let a = sites::disk_rescan(&ops, &node).await?;
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                DiskCmd::Add {
                    server,
                    tag,
                    capacity_gb,
                    weight_milli,
                    cluster,
                    dry_run,
                } => {
                    let a = servers::edit(&ops.ctl, &e, &cluster, "disk add", dry_run, |d, _| {
                        let id =
                            map::add_disk(&mut d.map, server, &tag, capacity_gb, weight_milli)?;
                        Ok(format!("disk {id} ({tag}) joins server {server} as new"))
                    })
                    .await?;
                    out::emit(&a, |a| a.text())?;
                }
                DiskCmd::State {
                    disk,
                    state,
                    cluster,
                    dry_run,
                } => {
                    let st = azlin_proto::placement::DiskState::parse(&state).ok_or_else(|| {
                        out::err(
                            out::USAGE,
                            "a disk state is new, burn-in, in, draining or out",
                        )
                    })?;
                    let a = servers::edit(&ops.ctl, &e, &cluster, "disk state", dry_run, |d, _| {
                        map::set_disk_state(&mut d.map, disk, st)?;
                        Ok(format!("disk {disk} becomes {}", st.as_str()))
                    })
                    .await?;
                    out::emit(&a, |a| a.text())?;
                }
                DiskCmd::Weight {
                    disk,
                    weight_milli,
                    cluster,
                    dry_run,
                } => {
                    let a =
                        servers::edit(&ops.ctl, &e, &cluster, "disk weight", dry_run, |d, _| {
                            map::set_disk_weight(&mut d.map, disk, weight_milli)?;
                            Ok(format!("disk {disk} gets weight {weight_milli}"))
                        })
                        .await?;
                    out::emit(&a, |a| a.text())?;
                }
                DiskCmd::Replace {
                    serial,
                    dead,
                    cluster,
                    dry_run,
                } => {
                    let (d0, _) = map::draft(&ops.ctl, &e, &cluster).await?;
                    let old = map::disk_by_serial(&d0, &serial).ok_or_else(|| {
                        out::err(
                            out::NOT_FOUND,
                            format!("no disk with serial {serial} in the draft"),
                        )
                    })?;
                    let server = d0.map.disk(old).map(|k| k.server).unwrap_or(0);
                    let report = servers::report(&ops.ctl, &e, server).await?;
                    let a = servers::edit(&ops.ctl, &e, &cluster, "disk replace", dry_run, |d, _| {
                        let Some((inv, serials, _)) = &report else {
                            map::set_disk_state(&mut d.map, old, if dead { azlin_proto::placement::DiskState::Out } else { azlin_proto::placement::DiskState::Draining })?;
                            return Ok(format!("disk {old} ({serial}) leaves; server {server} has not reported the new disk yet (`azctl server confirm {server}` later)"));
                        };
                        let c = map::replace_disk(d, old, dead, inv, serials)?;
                        Ok(format!(
                            "disk {old} ({serial}) leaves; {} new disk(s) into burn-in, {} refused",
                            c.added.len(),
                            c.refused.len()
                        ))
                    })
                    .await?;
                    out::emit(&a, |a| a.text())?;
                }
                DiskCmd::Compact {
                    disk,
                    abort,
                    cluster,
                    dry_run,
                } => {
                    if abort {
                        let d = health::compact_abort(&ops, &cluster, disk).await?;
                        out::emit(&d, |d| d.text())?;
                        return Ok(finding(d.ok()));
                    }
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = health::compact(&ops, &cluster, disk, dry_run).await?;
                    out::emit(&a, |a| a.text())?;
                }
            }
        }
        Cmd::Meta { cmd } => {
            let e = env_of(&cfg, &env)?;
            match cmd {
                meta::MetaCmd::Skip {
                    index,
                    cluster,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let ops = ops_for(&cfg, &e).await?;
                    let run = admitted.op();
                    let a = meta::skip(&ops, &cluster, index, yes, dry_run, run).await?;
                    out::emit(&a, |a| action_text(a, meta::skip_text))?;
                }
                meta::MetaCmd::Retry {
                    index,
                    cluster,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let ops = ops_for(&cfg, &e).await?;
                    let run = admitted.op();
                    let a = meta::retry(&ops, &cluster, index, yes, dry_run, run).await?;
                    out::emit(&a, |a| action_text(a, meta::retry_text))?;
                }
            }
        }
        Cmd::Map { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            let link = |mbps: Option<u64>| {
                mbps.map(|m| m.saturating_mul(125_000))
                    .unwrap_or(map::DEFAULT_LINK_BYTES_PER_SEC)
            };
            match cmd {
                MapCmd::Show { cluster } => {
                    let d = map::show(&ctl, &e, &cluster).await?;
                    out::emit(&d, map::show_text)?;
                }
                MapCmd::Address { cluster, dns, qr } => {
                    let asked = first_address::Asked { cluster, dns, qr };
                    let doc = first_address::show(&ctl, &e, &asked).await?;
                    out::emit(&doc, first_address::text_of)?;
                    return Ok(finding(doc.is_right()));
                }
                MapCmd::Init { cluster, rule } => {
                    let (mut d, _) = map::draft(&ctl, &e, &cluster).await?;
                    if d.base_epoch == 0 && d.map.servers.is_empty() {
                        map::set_rule(&mut d.map, &rule)?;
                    }
                    map::save_draft(&e, &d)?;
                    out::emit(&serde_json::json!({ "draft": d }), |_| {
                        format!("draft of epoch {} for cluster {cluster}\n", d.map.epoch)
                    })?;
                }
                MapCmd::Rule { name, cluster } => {
                    let (mut d, _) = map::draft(&ctl, &e, &cluster).await?;
                    map::set_rule(&mut d.map, &name)?;
                    map::save_draft(&e, &d)?;
                    out::emit(
                        &serde_json::json!({ "rule": name, "draft_epoch": d.map.epoch }),
                        |_| format!("draft rule: {name}; `azctl map plan` shows what it moves\n"),
                    )?;
                }
                MapCmd::Operator { name, cluster } => {
                    let (mut d, _) = map::draft(&ctl, &e, &cluster).await?;
                    map::set_operator(&mut d.map, &name)?;
                    map::save_draft(&e, &d)?;
                    out::emit(
                        &serde_json::json!({ "operator": d.map.operator, "draft_epoch": d.map.epoch }),
                        |_| format!("draft operator: {}\n", d.map.operator),
                    )?;
                }
                MapCmd::SignUp { args, cluster } => {
                    let sign_up = args.read()?;
                    let (mut d, _) = map::draft(&ctl, &e, &cluster).await?;
                    map::set_sign_up(&mut d.map, sign_up)?;
                    map::save_draft(&e, &d)?;
                    out::emit(
                        &serde_json::json!({ "sign_up": d.map.sign_up, "draft_epoch": d.map.epoch }),
                        |_| format!("draft sign-up: {}\n", map::sign_up_words(&d.map.sign_up)),
                    )?;
                }
                MapCmd::PayAt { args, cluster } => {
                    let (mut d, _) = map::draft(&ctl, &e, &cluster).await?;
                    map::set_pay_at(&mut d.map, args.read())?;
                    map::save_draft(&e, &d)?;
                    out::emit(
                        &serde_json::json!({ "pay_at": d.map.pay_at, "draft_epoch": d.map.epoch }),
                        |_| format!("draft site for paying: {}\n", map::pay_at_words(&d.map.pay_at)),
                    )?;
                }
                MapCmd::TimeServers { args, cluster } => {
                    let servers = args.read()?;
                    let (mut d, _) = map::draft(&ctl, &e, &cluster).await?;
                    map::set_time_servers(&mut d.map, servers)?;
                    map::save_draft(&e, &d)?;
                    out::emit(
                        &serde_json::json!({ "time_servers": d.map.time_servers, "draft_epoch": d.map.epoch }),
                        |_| format!("draft time servers: {}\n", map::time_servers_words(&d.map.time_servers)),
                    )?;
                }
                MapCmd::GroupKey {
                    cmd: map::GroupKeyCmd::Set { server, cluster },
                } => {
                    let named = map::group_key(&ctl, &e, &cluster, server).await?;
                    out::emit(&named, ToString::to_string)?;
                }
                MapCmd::GroupKey {
                    cmd: map::GroupKeyCmd::Revoke { ended },
                } => {
                    let role = azlin_keycert::Role::Group;
                    let a = map::revoke_key(&ctl, &e, role, &ended, yes).await?;
                    out::emit(&a, |a| action_text(a, map::revoke_text))?;
                }
                MapCmd::PaymentsKey {
                    cmd: map::PaymentsKeyCmd::Set { file, cluster },
                } => {
                    let named = map::payments_key(&ctl, &e, &cluster, file.as_deref()).await?;
                    out::emit(&named, ToString::to_string)?;
                }
                MapCmd::PaymentsKey {
                    cmd: map::PaymentsKeyCmd::Revoke { ended },
                } => {
                    let role = azlin_keycert::Role::Payments;
                    let a = map::revoke_key(&ctl, &e, role, &ended, yes).await?;
                    out::emit(&a, |a| action_text(a, map::revoke_text))?;
                }
                MapCmd::Voters {
                    count,
                    among,
                    cluster,
                } => {
                    let (mut d, _) = map::draft(&ctl, &e, &cluster).await?;
                    map::set_voters(&mut d.map, count, &among)?;
                    map::save_draft(&e, &d)?;
                    let voting = d.map.voting();
                    out::emit(
                        &serde_json::json!({ "voters": voting, "draft_epoch": d.map.epoch }),
                        |_| format!("draft voters: servers {voting:?}\n"),
                    )?;
                }
                MapCmd::DcAdd {
                    name,
                    metro,
                    cluster,
                } => {
                    let (mut d, _) = map::draft(&ctl, &e, &cluster).await?;
                    let id = map::ensure_dc(&mut d.map, &name, &metro);
                    map::save_draft(&e, &d)?;
                    out::emit(&serde_json::json!({ "dc": id, "name": name }), |_| {
                        format!("datacenter {name} is {id} in the draft\n")
                    })?;
                }
                MapCmd::Plan { cluster, link_mbps } => {
                    let (mut d, published) = map::draft(&ctl, &e, &cluster).await?;
                    let (ev, _, waits) = map::promote_waiting(&ctl, &e, &mut d).await?;
                    let mut p = map::plan_doc(
                        published.as_ref(),
                        &d,
                        &ev,
                        map::stored_bytes(&ctl).await?,
                        link(link_mbps),
                    );
                    p.warnings.extend(waits);
                    if let Some(map) = &published {
                        let unread = map::unread(&ctl, &e, map)?;
                        p.warnings
                            .extend(unread.iter().flat_map(map::UnreadMap::lines));
                    }
                    let ok = p.ok;
                    out::emit(&p, map::plan_text)?;
                    return Ok(finding(ok));
                }
                MapCmd::Apply {
                    cluster,
                    link_mbps,
                    dry_run,
                    dev_skip_burnin,
                    draft_hash,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = map::apply(
                        &ctl,
                        &e,
                        &cluster,
                        link(link_mbps),
                        yes,
                        dry_run,
                        dev_skip_burnin,
                        draft_hash.as_deref(),
                    )
                    .await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!(
                                "published epoch {} (hash {})\n`azctl map progress` shows how far it spread\n",
                                a.result["epoch"],
                                a.result["hash"].as_str().and_then(|h| h.get(..12)).unwrap_or("-")
                            )
                        })
                    })?;
                }
                MapCmd::Settle {
                    cluster,
                    counts,
                    root,
                    new_key,
                    lose_files,
                    dry_run,
                } => {
                    let file = root.file();
                    let root = map::Root::of(file.as_ref());
                    let answers = map::Answers {
                        counts: counts.as_deref(),
                        new_key,
                        lose_files,
                        yes,
                        dry_run,
                    };
                    let a = map::settle(&ctl, &e, &cluster, root, answers).await?;
                    out::emit(&a, |a| action_text(a, map::settle::settle_text))?;
                }
                MapCmd::DropRows { cluster, dry_run } => {
                    let a = map::drop_rows(&ctl, &e, &cluster, yes, dry_run).await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            let gone = a.result["rows"].as_array().map_or(0, Vec::len);
                            format!("{gone} rows taken away\n")
                        })
                    })?;
                }
                MapCmd::Progress { cluster } => {
                    let p = map::progress(&ctl, &e, &cluster).await?;
                    out::emit(&p, map::progress_text)?;
                }
                MapCmd::Draft { discard } => {
                    if discard {
                        map::discard_draft(&e)?;
                    }
                    let d = map::load_draft(&e)?;
                    out::emit(
                        &serde_json::json!({ "draft": d, "path": map::draft_path(&e) }),
                        |_| match &d {
                            Some(d) => format!(
                                "draft of epoch {} at {}\n",
                                d.map.epoch,
                                map::draft_path(&e).display()
                            ),
                            None => "no draft\n".to_string(),
                        },
                    )?;
                }
                MapCmd::Key { cmd } => match cmd {
                    MapKeyCmd::Init { cluster, root } => {
                        let file = root.file();
                        let root = map::Root::of(file.as_ref());
                        let (k, made) = map::key_init_for(&ctl, &e, &cluster, root).await?;
                        out::emit(
                            &serde_json::json!({ "gen": k.gen, "root": k.root(), "made": made }),
                            |_| {
                                format!(
                                    "map key g{} ({})\nnode.toml: [map] root = \"{}\"\n",
                                    k.gen,
                                    if made { "new" } else { "already there" },
                                    k.root()
                                )
                            },
                        )?;
                    }
                    MapKeyCmd::Show => {
                        let k = map::own_card_checked(&e)?.ok_or_else(|| {
                            out::err(
                                out::NOT_CONFIGURED,
                                "no map key in this keychain: `azctl map key init`",
                            )
                        })?;
                        let doc = map::key_doc(&k, &map::own_trust(&ctl, &e).await?);
                        out::emit(&doc, map::key_text)?;
                    }
                    MapKeyCmd::Rotate {
                        root,
                        dry_run,
                        plan_hash,
                        leave_unread,
                        stolen,
                    } => {
                        let not_signed_here = match &plan_hash {
                            Some(hash) => map::NotSignedHere::Read(hash),
                            None if leave_unread => map::NotSignedHere::LeaveOut,
                            None => map::NotSignedHere::Ask,
                        };
                        let file = root.file();
                        let root = map::Root::of(file.as_ref());
                        let old_key = if stolen {
                            map::OldKey::EndsNow
                        } else {
                            map::OldKey::SignsOneMoreDay
                        };
                        let a = map::rotate(&ctl, &e, root, old_key, not_signed_here, yes, dry_run)
                            .await?;
                        out::emit(&a, |a| action_text(a, map::rotate::rotate_text))?;
                    }
                },
            }
        }
        Cmd::Server { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                ServerCmd::Add {
                    name,
                    dc,
                    metro,
                    provider,
                    provider_ref,
                    site,
                    profile,
                    public_ip,
                    private_ip,
                    ipmi_addr,
                    ipmi_user,
                    ipmi_password,
                    link_gbit,
                    notes,
                    block,
                    slot,
                    boot,
                    out: out_dir,
                    offsite: with_offsite,
                    price,
                    currency,
                    purchase_date,
                    invoice,
                    supplier,
                    rent,
                    contract_terms,
                    depreciation,
                    life_months,
                    vat,
                    cluster,
                    no_offsite,
                    replace,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let ipmi_password = match ipmi_password {
                        Some(v) => {
                            Some(config::secret_arg(v.expose(), "the IPMI password")?.into())
                        }
                        None => crate::ctx::var("AZLIN_IPMI_PASSWORD")
                            .ok()
                            .filter(|v| !v.is_empty())
                            .map(Into::into),
                    };
                    let spec = servers::AddSpec {
                        out_dir: out_dir.unwrap_or_else(|| golive::server_dir(&e, &name)),
                        name,
                        cluster,
                        dc,
                        metro,
                        profile,
                        info: azlin_proto::inventory::ServerInfo {
                            provider,
                            provider_ref,
                            site,
                            public_addrs: public_ip,
                            private_addrs: private_ip,
                            ipmi_addr,
                            link_gbit,
                            notes,
                        },
                        ipmi_user,
                        ipmi_password,
                        asset: azlin_proto::inventory::Asset {
                            kind: "server".into(),
                            purchase_price_cents: price
                                .as_deref()
                                .map(servers::cents)
                                .transpose()?,
                            currency,
                            purchase_date,
                            invoice_ref: invoice,
                            supplier,
                            monthly_rent_cents: rent.as_deref().map(servers::cents).transpose()?,
                            contract_terms,
                            depreciation_method: depreciation,
                            useful_life_months: life_months,
                            vat_treatment: vat,
                            ..Default::default()
                        },
                        block,
                        slot,
                        boot,
                        no_offsite,
                        replace,
                        offsite: if with_offsite {
                            Some(offsite::target(&cfg, &e, None)?)
                        } else {
                            None
                        },
                    };
                    let a = servers::add(&cfg, &ctl, &e, spec, yes, dry_run).await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!(
                                "server {} registered\nnode.toml: {}\n\n{}",
                                a.result["server"],
                                a.result["node_toml"].as_str().unwrap_or("-"),
                                a.result["boot"].as_str().unwrap_or("")
                            )
                        })
                    })?;
                }
                ServerCmd::Status { server, cluster } => {
                    let d = servers::status(&ctl, &e, &cluster, server).await?;
                    out::emit(&d, servers::server_text)?;
                }
                ServerCmd::Confirm {
                    server,
                    cluster,
                    dry_run,
                } => {
                    let d = servers::confirm(&ctl, &e, &cluster, server, dry_run).await?;
                    out::emit(&d, servers::server_text)?;
                }
                ServerCmd::Drain {
                    server,
                    cluster,
                    dry_run,
                } => {
                    let a = servers::edit(&ctl, &e, &cluster, "server drain", dry_run, |d, _| {
                        let n = map::drain_server(&mut d.map, server)?;
                        Ok(format!("server {server}: {n} disks start draining"))
                    })
                    .await?;
                    out::emit(&a, |a| a.text())?;
                }
                ServerCmd::Remove {
                    server,
                    force,
                    cluster,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = servers::edit(
                        &ctl,
                        &e,
                        &cluster,
                        "server remove",
                        dry_run,
                        |d, published| {
                            let n = map::remove_server(published, &mut d.map, server, force)?;
                            Ok(format!("server {server}: {n} disks go out"))
                        },
                    )
                    .await?;
                    out::emit(&a, |a| a.text())?;
                }
                ServerCmd::Adopt {
                    server,
                    dc,
                    metro,
                    cluster,
                } => {
                    let v = servers::adopt(&ctl, &e, &cluster, server, &dc, &metro).await?;
                    out::emit(&v, |v| {
                        format!(
                            "{} joins the map draft in {dc}; `azctl server confirm {server}` once it reported\n",
                            v["name"].as_str().unwrap_or("?")
                        )
                    })?;
                }
                ServerCmd::Papers(args) => {
                    let d = server_orders::papers::give(&ctl, &e, &args).await?;
                    out::emit(&d, server_orders::papers::text)?;
                }
                ServerCmd::List { cluster } => {
                    let v = servers::list(&ctl, &e, &cluster).await?;
                    out::emit(&v, |v| {
                        let mut t = String::new();
                        for s in v["servers"].as_array().into_iter().flatten() {
                            t.push_str(&format!(
                                "{:<12} {:>2} disks, {} in, {} in burn-in{}\n",
                                s["server"]["name"].as_str().unwrap_or("?"),
                                s["server"]["disks"],
                                s["server"]["in_disks"],
                                s["server"]["burn_in"],
                                if s["server"]["pending"].as_bool().unwrap_or(false) {
                                    " (waiting for its report)"
                                } else {
                                    ""
                                }
                            ));
                        }
                        if t.is_empty() {
                            t.push_str("no servers in the map draft\n");
                        }
                        t
                    })?;
                }
            }
        }
        Cmd::Repair { block, cmd } => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            match (block, cmd) {
                (Some(block), _) => {
                    let d = ops.repair_doc(&block).await?;
                    out::emit(&d, ops::repair_text)?;
                }
                (None, None) => {
                    let d = health::repair_status(&ops, map::DEFAULT_CLUSTER).await?;
                    out::emit(&d, health::repair_status_text)?;
                }
                (None, Some(RepairCmd::Status { cluster })) => {
                    let d = health::repair_status(&ops, &cluster).await?;
                    out::emit(&d, health::repair_status_text)?;
                }
                (None, Some(RepairCmd::Now { disk, pg, cluster })) => {
                    use azinit::contract::orders::pieces::First;
                    let first = match (disk, pg) {
                        (Some(disk), _) => First::Disk(disk),
                        (None, Some(group)) => First::Group(group),
                        (None, None) => First::TheWorst,
                    };
                    let d = health::repair_now(&ops, &cluster, first).await?;
                    out::emit(&d, |d| d.text())?;
                    return Ok(finding(d.ok()));
                }
                (None, Some(RepairCmd::Pause { for_, cluster })) => {
                    let secs = azlin_proto::time::parse_duration_secs(&for_).ok_or_else(|| {
                        out::err(out::USAGE, format!("{for_:?} is no duration (30m, 4h, 2d)"))
                    })?;
                    let d = health::repair_pause(&ops, &cluster, secs).await?;
                    out::emit(&d, |d| d.text())?;
                    return Ok(finding(d.ok()));
                }
                (None, Some(RepairCmd::Resume { cluster })) => {
                    let d = health::repair_resume(&ops, &cluster).await?;
                    out::emit(&d, |d| d.text())?;
                    return Ok(finding(d.ok()));
                }
            }
        }
        Cmd::Check {
            sample,
            pg,
            deep,
            cluster,
        } => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            let d = health::check(&ops, &cluster, sample, pg, deep).await?;
            let ok = d.verdict != azlin_proto::hwcheck::Level::Red;
            out::emit(&d, health::check_text)?;
            return Ok(finding(ok));
        }
        Cmd::Scrub {
            cmd:
                ScrubCmd::Start {
                    disk,
                    deep,
                    cluster,
                },
        } => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            let d = health::scrub_start(&ops, &cluster, disk, deep).await?;
            out::emit(&d, |d| d.text())?;
            return Ok(finding(d.ok()));
        }
        Cmd::Capacity => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            let d = ops.capacity_doc().await?;
            out::emit(&d, ops::capacity_text)?;
        }
        Cmd::Connections => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            let d = connections::report(&ops).await?;
            out::emit(&d, connections::text)?;
        }
        Cmd::Net {
            node,
            no_ping,
            no_dns,
        } => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            let d = net::report(
                &ops,
                &net::NetOpts {
                    node,
                    no_ping,
                    no_dns,
                },
            )
            .await?;
            out::emit(&d, net::text)?;
            return Ok(finding(d.ok));
        }
        Cmd::Speed {
            size,
            count,
            block,
            bucket,
            nodes,
        } => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            let d = speed::speed(
                &ops,
                &speed::SpeedOpts {
                    size: control::parse_size(&size)?.get().max(1),
                    count: count.max(1),
                    block,
                    bucket,
                    nodes,
                },
            )
            .await?;
            out::emit(&d, speed::speed_text)?;
            return Ok(finding(d.ok));
        }
        Cmd::Selftest {
            size,
            block,
            bucket,
            nodes,
        } => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            let d = speed::selftest(
                &ops,
                &speed::SelftestOpts {
                    size: control::parse_size(&size)?.get().max(1),
                    block,
                    bucket,
                    nodes,
                },
            )
            .await?;
            out::emit(&d, speed::selftest_text)?;
            return Ok(finding(d.ok));
        }
        Cmd::Reports { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ops = ops_for(&cfg, &e).await?;
            match cmd {
                None => {
                    let d = ops.reports_doc(false).await?;
                    out::emit(&d, ops::reports_text)?;
                }
                Some(ReportsCmd::All) => {
                    let d = ops.reports_doc(true).await?;
                    out::emit(&d, ops::reports_text)?;
                }
                Some(ReportsCmd::Show { id }) => {
                    let d = ops.report_show(id).await?;
                    out::emit(&d, ops::report_show_text)?;
                }
                Some(ReportsCmd::Add {
                    url,
                    reason,
                    category,
                    reporter_name,
                    reporter_email,
                }) => {
                    let a = ops
                        .report_add(&ops::NewReport {
                            url,
                            reason,
                            category,
                            reporter_name,
                            reporter_email,
                            received_at: None,
                        })
                        .await?;
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                Some(ReportsCmd::Decide {
                    id,
                    decision,
                    block,
                    dry_run,
                }) => {
                    if !dry_run {
                        live_guard(&cfg, &e, yes).await?;
                        if block
                            && !config::confirm(&format!("block the link of report #{id}?"), yes)?
                        {
                            return Ok(1);
                        }
                    }
                    let a = ops.report_decide(id, &decision, block, dry_run).await?;
                    out::emit(&a, |a| {
                        action_text(a, |_| format!("report #{id} decided\n"))
                    })?;
                }
            }
        }
        Cmd::Prices { cmd } => {
            let e = env_of(&cfg, &env)?;
            let done = |a: &Action| action_text(a, out::done_line);
            match cmd {
                PricesCmd::Compute {
                    params,
                    competitors,
                    mix,
                    customers,
                    yearly_permille,
                    fill_permille,
                    offline,
                    floor_fill,
                    floor_margin,
                    cost_per_tb,
                    undercut,
                    endings,
                } => {
                    let flags = prices::ParamFlags {
                        floor_fill,
                        floor_margin,
                        cost_per_tb,
                        undercut,
                        endings,
                    };
                    let mut s = prices::ScenarioInput {
                        customers,
                        yearly_permille,
                        fill_permille,
                        ..prices::ScenarioInput::default()
                    };
                    if let Some(m) = mix.as_deref() {
                        s.parse_mix(m)?;
                    }
                    let ctl = if offline {
                        None
                    } else {
                        Some(ctl_for(&cfg, &e).await?)
                    };
                    let d = prices::compute(
                        ctl.as_ref(),
                        &e,
                        params.as_deref(),
                        &flags,
                        competitors,
                        &s,
                    )
                    .await?;
                    out::emit(&d, prices::compute_text)?;
                    return Ok(0);
                }
                _ => {}
            }
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                PricesCmd::Show => {
                    let d = prices::show(&ctl, &e).await?;
                    out::emit(&d, prices::show_text)?;
                }
                PricesCmd::Draft { cmd } => match cmd {
                    PriceDraftCmd::List => {
                        let d = prices::drafts(&ctl).await?;
                        out::emit(&d, |d| {
                            d.iter()
                                .map(|x| {
                                    format!(
                                        "{} ({} tiers{})\n",
                                        x.name,
                                        x.tiers,
                                        if x.computed { ", computed" } else { "" }
                                    )
                                })
                                .collect()
                        })?;
                    }
                    PriceDraftCmd::Show { name } => {
                        let d = prices::draft(&ctl, &name).await?;
                        out::emit(&d, |d| {
                            format!(
                                "{}\n",
                                serde_json::to_string_pretty(&d.ladder).unwrap_or_default()
                            )
                        })?;
                    }
                    PriceDraftCmd::Seed { dry_run } => {
                        let a = prices::draft_seed(&ctl, dry_run, yes).await?;
                        out::emit(&a, done)?;
                    }
                    PriceDraftCmd::Compute {
                        name,
                        params,
                        competitors,
                        floor_fill,
                        floor_margin,
                        cost_per_tb,
                        undercut,
                        endings,
                        dry_run,
                    } => {
                        let flags = prices::ParamFlags {
                            floor_fill,
                            floor_margin,
                            cost_per_tb,
                            undercut,
                            endings,
                        };
                        let a = prices::draft_compute(
                            &ctl,
                            &e,
                            &name,
                            params.as_deref(),
                            &flags,
                            competitors,
                            dry_run,
                            yes,
                        )
                        .await?;
                        out::emit(&a, done)?;
                    }
                    PriceDraftCmd::Set {
                        name,
                        file,
                        dry_run,
                    } => {
                        let a = prices::draft_set(&ctl, &name, &file, dry_run, yes).await?;
                        out::emit(&a, done)?;
                    }
                    PriceDraftCmd::Delete { name, dry_run } => {
                        let a = prices::draft_delete(&ctl, &name, dry_run, yes).await?;
                        out::emit(&a, done)?;
                    }
                },
                PricesCmd::Plan {
                    name,
                    from,
                    currencies,
                } => {
                    let p = prices::plan(&ctl, &e, &name, from.as_deref(), currencies.as_deref())
                        .await?;
                    let ok = p.ok;
                    out::emit(&p, prices::plan_text)?;
                    return Ok(finding(ok));
                }
                PricesCmd::Apply {
                    name,
                    from,
                    until,
                    currencies,
                    dry_run,
                    draft_hash,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = prices::apply(
                        &cfg,
                        &ctl,
                        &e,
                        &name,
                        from.as_deref(),
                        until.as_deref(),
                        currencies.as_deref(),
                        yes,
                        dry_run,
                        draft_hash.as_deref(),
                    )
                    .await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!(
                                "signed price ladder version {} for new customers\n{}{}",
                                a.result["version"],
                                a.result["issuer_keys"]["error"]
                                    .as_str()
                                    .map(|e| format!("ISSUER KEYS NOT MADE: {e}\n"))
                                    .unwrap_or_default(),
                                a.result["next"]
                                    .as_str()
                                    .map(|n| format!("next: {n}\n"))
                                    .unwrap_or_default()
                            )
                        })
                    })?;
                }
                PricesCmd::Schedule {
                    from_version,
                    to_version,
                    effective,
                    announce,
                    tiers,
                    note,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = prices::schedule(
                        &ctl,
                        &e,
                        from_version,
                        to_version,
                        &tiers,
                        &effective,
                        announce.as_deref(),
                        &note,
                        yes,
                        dry_run,
                    )
                    .await?;
                    out::emit(&a, done)?;
                }
                PricesCmd::Rates {
                    ecb,
                    set,
                    date,
                    source,
                    reset,
                    dry_run,
                } => {
                    if !ecb && set.is_empty() && !reset {
                        let d = prices::rates_show(&ctl).await?;
                        out::emit(&d, prices::rates_text)?;
                    } else {
                        live_guard_unless(&cfg, dry_run, &e, yes).await?;
                        let u = prices::RatesUpdate {
                            ecb,
                            set,
                            date,
                            source,
                            reset,
                        };
                        let a = prices::rates_update(&ctl, &u, dry_run, yes).await?;
                        out::emit(&a, done)?;
                    }
                }
                PricesCmd::Competitors { cmd } => match cmd {
                    CompetitorsCmd::Show => {
                        let d = prices::competitors_show(&ctl, &e).await?;
                        out::emit(&d, prices::competitors_text)?;
                    }
                    CompetitorsCmd::Seed { dry_run } => {
                        live_guard_unless(&cfg, dry_run, &e, yes).await?;
                        let a = prices::competitors_apply(&ctl, &e, None, yes, dry_run).await?;
                        out::emit(&a, done)?;
                    }
                    CompetitorsCmd::Apply { file, dry_run } => {
                        live_guard_unless(&cfg, dry_run, &e, yes).await?;
                        let a =
                            prices::competitors_apply(&ctl, &e, Some(&file), yes, dry_run).await?;
                        out::emit(&a, done)?;
                    }
                },
                PricesCmd::Compute { .. } => {}
            }
        }
        Cmd::Golive { cmd } => match cmd {
            GoliveCmd::Payments => {
                let e = env_of(&cfg, &env)?;
                let http = acme::LiveHttp(http::client(std::time::Duration::from_secs(30))?);
                let d = pay_preflight::doc(&cfg, &e, &http).await?;
                out::emit(&d, pay_preflight::text)?;
            }
        },
        Cmd::Account { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                AccountCmd::Invite(args) => {
                    let invited = account_invite::invite(&ctl, &e, &args).await?;
                    out::emit(&invited, account_invite::text)?;
                }
                AccountCmd::Set(args) => {
                    let done = account_set::set(&ctl, &e, &args).await?;
                    out::emit(&done, |done| account_set::text(done, azinit::util::now()))?;
                }
                AccountCmd::Order(cmd) => {
                    live_guard_unless(&cfg, cmd.dry_run(), &e, yes).await?;
                    let a = account_order::order(&ctl, &e, &cmd, yes).await?;
                    out::emit(&a, |a| action_text(a, account_order::text))?;
                }
            }
        }
        // no environment and no control database: a computer that has neither runs this
        Cmd::Pay { cmd } => match cmd {
            PayCmd::Deliver {
                site,
                storage,
                key_file,
                folder,
            } => {
                let between = pay_deliver::Between {
                    site,
                    storage,
                    key_file,
                    folder,
                };
                let round = pay_deliver::deliver(&between).await?;
                out::emit(&round, |round| format!("{}\n", pay_deliver::text(round)))?;
                return Ok(finding(round.is_whole()));
            }
            PayCmd::SignAgain { site, key_file } => {
                let accounts = pay_deliver::all_again(&site, &key_file).await?;
                out::emit(&serde_json::json!({ "accounts": accounts }), |_| {
                    format!("{accounts} accounts get a new entitlement; `azctl pay deliver` brings them\n")
                })?;
            }
        },
        Cmd::Payments { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                PaymentsCmd::List { all, kind, days } => {
                    let d = payments::list_doc(&ctl, all, kind.as_deref(), days).await?;
                    out::emit(&d, payments::list_text)?;
                }
                PaymentsCmd::Case {
                    account,
                    months,
                    order,
                } => match case::Said::of(account.as_deref(), &months) {
                    case::Said::Nothing => {
                        let d = case::open_doc(&ctl).await?;
                        out::emit(&d, case::open_text)?;
                    }
                    said @ (case::Said::Nobody | case::Said::Key(_) | case::Said::Months(_)) => {
                        let d = case::doc(&ctl, said, order.as_deref()).await?;
                        out::emit(&d, case::text)?;
                    }
                },
                PaymentsCmd::Show { id } => {
                    let d = payments::show_doc(&ctl, id).await?;
                    out::emit(&d, payments::show_text)?;
                }
                PaymentsCmd::Accept { id, note, dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = payments::accept(&ctl, id, note.as_deref(), yes, dry_run).await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                // a `money` row of the command table: it asks and writes the audit row first (no arm of its own guard)
                PaymentsCmd::Keep { id, note, dry_run } => {
                    let a = payments::keep(&ctl, id, note.as_deref(), yes, dry_run).await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                PaymentsCmd::StopMandate { id, dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = payments::stop_mandate(&ctl, id, yes, dry_run).await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                // the command table asks and writes the audit row first (a `money` row): no arm of
                // its own guard (`no_new_arm_guards_itself_by_hand`)
                PaymentsCmd::Restore { id, note, dry_run } => {
                    let a = payments::restore(&ctl, id, note.as_deref(), yes, dry_run).await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                PaymentsCmd::Unsettled => {
                    let d = payments::unsettled_doc(&ctl).await?;
                    out::emit(&d, payments::unsettled_text)?;
                }
                PaymentsCmd::Settle { id, eur, dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = payments::settle(&ctl, id, &eur, yes, dry_run).await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                PaymentsCmd::ImportSettlement {
                    provider,
                    file,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a =
                        payments::import_settlement(&ctl, &provider, &file, yes, dry_run).await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                PaymentsCmd::Reconcile { provider, file } => {
                    let d = payments::reconcile_doc(&ctl, &provider, &file).await?;
                    out::emit(&d, payments::reconcile_text)?;
                }
                PaymentsCmd::Refund {
                    id,
                    payment,
                    amount,
                    months,
                    account,
                    retry,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = payments::refund(
                        &cfg,
                        &ctl,
                        &e,
                        id,
                        payment.as_deref(),
                        amount.as_deref(),
                        case::Said::of(account.as_deref(), &months),
                        retry,
                        yes,
                        dry_run,
                    )
                    .await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            format!("{}: asked; the provider's webhook books it\n", a.summary)
                        })
                    })?;
                }
                PaymentsCmd::Cash { cmd } => match cmd {
                    CashCmd::List => {
                        let d = cash::list(&ctl).await?;
                        out::emit(&d, cash::list_text)?;
                    }
                    CashCmd::Show { code } => {
                        let d = cash::show(&ctl, &cfg, &e, &code).await?;
                        out::emit(&d, cash::show_text)?;
                    }
                    CashCmd::Activate {
                        code,
                        received,
                        accept_short,
                        dry_run,
                    } => {
                        live_guard_unless(&cfg, dry_run, &e, yes).await?;
                        let a = cash::activate(
                            &ctl,
                            &cfg,
                            &e,
                            &code,
                            received,
                            accept_short,
                            yes,
                            dry_run,
                        )
                        .await?;
                        out::emit(&a, |a| action_text(a, out::done_line))?;
                    }
                    CashCmd::Reject {
                        code,
                        reason,
                        dry_run,
                    } => {
                        live_guard_unless(&cfg, dry_run, &e, yes).await?;
                        let a = cash::reject(&ctl, &cfg, &e, &code, &reason, yes, dry_run).await?;
                        out::emit(&a, |a| action_text(a, out::done_line))?;
                    }
                    // the command table asks and writes the audit row first (a `money` row)
                    CashCmd::Refund {
                        code,
                        amount,
                        months,
                        account,
                        dry_run,
                    } => {
                        let at = case::Said::of(account.as_deref(), &months);
                        let a =
                            cash::refund(&ctl, &cfg, &e, &code, amount, at, yes, dry_run).await?;
                        out::emit(&a, |a| action_text(a, out::done_line))?;
                    }
                },
            }
        }
        Cmd::Drives { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            let a = match cmd {
                DrivesCmd::Bans => {
                    let d = drives::bans(&ctl).await?;
                    out::emit(&d, drives::bans_text)?;
                    return Ok(0);
                }
                DrivesCmd::Ban {
                    drive,
                    reason,
                    grace,
                    without_share_blocks,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let blocks = without_share_blocks;
                    drives::ban(&ctl, &drive, &reason, grace, blocks, yes, dry_run).await?
                }
                DrivesCmd::Unban { drive, dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    drives::unban(&ctl, &drive, yes, dry_run).await?
                }
                DrivesCmd::DeleteObjects {
                    drive,
                    share,
                    keys,
                    reason,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let link = share.as_deref();
                    let a =
                        drives::delete_objects(&ctl, &drive, link, &keys, &reason, yes, dry_run)
                            .await?;
                    // keys the nodes did not delete: the run is done in part, and exits 1 (C6-6)
                    if a.result["failed"].as_i64().unwrap_or(0) > 0 {
                        a.degraded()
                    } else {
                        a
                    }
                }
            };
            out::emit(&a, |a| action_text(a, out::done_line))?;
        }
        Cmd::Archive { cmd } => {
            let e = env_of(&cfg, &env)?;
            let a = match cmd {
                ArchiveCmd::List => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    let d = archive::review(&ctl).await?;
                    out::emit(&d, archive::review_text)?;
                    return Ok(0);
                }
                ArchiveCmd::Export {
                    drive,
                    to,
                    label,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let ctl = ctl_for(&cfg, &e).await?;
                    archive::export(&ctl, &drive, &to, label.as_deref(), yes, dry_run).await?
                }
                ArchiveCmd::Verify { drive, from } => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    archive::verify(&ctl, &drive, from.as_deref()).await?
                }
                ArchiveCmd::ReleaseLive { drive, dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let ops = ops_for(&cfg, &e).await?;
                    archive::release_live(&ops, &drive, yes, dry_run).await?
                }
                ArchiveCmd::Erased { drive, dry_run } => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    archive::erased(&ctl, &drive, yes, dry_run).await?
                }
                ArchiveCmd::Import {
                    drive,
                    from,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let ctl = ctl_for(&cfg, &e).await?;
                    archive::import(&ctl, &drive, &from, yes, dry_run).await?
                }
            };
            out::emit(&a, |a| action_text(a, out::done_line))?;
        }
        Cmd::Finance { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            let done = |a: &Action| action_text(a, out::done_line);
            match cmd {
                FinanceCmd::Summary { year } => {
                    let d = finance::summary(&ctl, year).await?;
                    out::emit(&d, finance::summary_text)?;
                }
                FinanceCmd::Ustva {
                    period,
                    input_vat,
                    special_prepayment,
                    xml,
                    corrected,
                } => {
                    let (input, special) = (input_vat.as_deref(), special_prepayment.as_deref());
                    let d = finance::ustva(
                        &ctl,
                        &e,
                        &period,
                        input,
                        special,
                        xml.as_deref(),
                        corrected,
                    )
                    .await?;
                    out::emit(&d, finance::ustva_text)?;
                    // an error of the dry run is a finding
                    let blocked = d
                        .checks
                        .iter()
                        .any(|c| c.level == azlin_tax::elster::Level::Error);
                    return Ok(finding(!blocked));
                }
                FinanceCmd::Oss { quarter, csv } => {
                    let d = finance::oss(&ctl, &quarter, csv.as_deref()).await?;
                    out::emit(&d, finance::oss_text)?;
                    // a CSV asked for and not written is a finding
                    return Ok(finding(csv.is_none() || d.csv_path.is_some()));
                }
                FinanceCmd::Datev {
                    from,
                    to,
                    out: file,
                } => {
                    let d = finance::datev(&ctl, &from, &to, &file).await?;
                    out::emit(&d, finance::datev_text)?;
                }
                FinanceCmd::Journal { from, to } => {
                    let d = finance::journal(&ctl, from.as_deref(), to.as_deref()).await?;
                    out::emit(&d, finance::journal_text)?;
                    return Ok(finding(d.verified));
                }
                FinanceCmd::Evidence { days } => {
                    let d = finance::evidence(&ctl, days).await?;
                    out::emit(&d, finance::evidence_text)?;
                }
                FinanceCmd::Rates { check } => {
                    let d = finance::rates_cmd(&ctl, check).await?;
                    out::emit(&d, finance::rates_text)?;
                    return Ok(finding(d.check.as_ref().is_none_or(|c| c.ok)));
                }
                FinanceCmd::Deadlines => {
                    let d = finance::deadlines_cmd(&ctl).await?;
                    out::emit(&d, finance::deadlines_text)?;
                }
                FinanceCmd::Costs {
                    month,
                    model,
                    customers,
                    cash,
                    one_time_paid,
                } => {
                    let api = providers::Api::new(cfg.clone(), e.clone(), false);
                    let args = bookkeeping::CostsArgs {
                        month,
                        model,
                        customers,
                        cash,
                        one_time_paid,
                    };
                    let d = finance::costs_with_books(&api, &ctl, &e, &args).await?;
                    out::emit(&d, finance::costs_text)?;
                }
                FinanceCmd::Assets { year } => {
                    let d = bookkeeping::assets_cmd(&ctl, &e, year).await?;
                    out::emit(&d, bookkeeping::assets_text)?;
                    return Ok(finding(d.closable));
                }
                FinanceCmd::Invoice { cmd } => {
                    let a = match cmd {
                        InvoiceCmd::Add {
                            supplier,
                            number,
                            day,
                            net,
                            vat,
                            treatment,
                            category,
                            from,
                            to,
                            asset,
                            paid,
                            note,
                            dry_run,
                        } => {
                            live_guard_unless(&cfg, dry_run, &e, yes).await?;
                            let args = bookkeeping::InvoiceArgs {
                                supplier,
                                number,
                                day,
                                net,
                                vat,
                                treatment,
                                category,
                                from,
                                to,
                                asset,
                                paid,
                                note,
                            };
                            bookkeeping::invoice_add(&ctl, &args, yes, dry_run).await?
                        }
                        InvoiceCmd::Storno {
                            seq,
                            reason,
                            dry_run,
                        } => {
                            live_guard_unless(&cfg, dry_run, &e, yes).await?;
                            bookkeeping::invoice_storno(&ctl, seq, &reason, yes, dry_run).await?
                        }
                        InvoiceCmd::Paid { seq, day, dry_run } => {
                            live_guard_unless(&cfg, dry_run, &e, yes).await?;
                            bookkeeping::invoice_paid(&ctl, seq, &day, yes, dry_run).await?
                        }
                    };
                    out::emit(&a, done)?;
                }
                FinanceCmd::Book {
                    day,
                    debit,
                    credit,
                    amount,
                    doc,
                    text,
                    tax,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let args = bookkeeping::BookArgs {
                        day,
                        debit,
                        credit,
                        amount,
                        doc,
                        text,
                        tax,
                    };
                    let a = bookkeeping::book(&ctl, &args, yes, dry_run).await?;
                    out::emit(&a, done)?;
                }
                FinanceCmd::Ledger { year } => {
                    let d = bookkeeping::ledger_cmd(&ctl, &e, year).await?;
                    out::emit(&d, bookkeeping::ledger_text)?;
                    return Ok(finding(d.verified && d.findings.is_empty()));
                }
                FinanceCmd::Yearend {
                    year,
                    post,
                    dry_run,
                } => {
                    if post {
                        live_guard_unless(&cfg, dry_run, &e, yes).await?;
                        let a = bookkeeping::yearend_post(&ctl, &e, year, yes, dry_run).await?;
                        out::emit(&a, done)?;
                    } else {
                        let d = bookkeeping::yearend_cmd(&ctl, &e, year).await?;
                        out::emit(&d, bookkeeping::yearend_text)?;
                        return Ok(finding(d.yearend.findings.is_empty()));
                    }
                }
                FinanceCmd::Ebilanz {
                    year,
                    out: file,
                    elster,
                } => {
                    let d =
                        bookkeeping::ebilanz_cmd(&ctl, &e, year, &file, elster.as_deref()).await?;
                    out::emit(&d, bookkeeping::files_text)?;
                    let blocked = d
                        .checks
                        .iter()
                        .any(|c| c.level == azlin_tax::elster::Level::Error);
                    return Ok(finding(!blocked));
                }
                FinanceCmd::Annual { year } => {
                    let d = bookkeeping::annual_cmd(&ctl, &e, year).await?;
                    out::emit(&d, bookkeeping::annual_text)?;
                }
                FinanceCmd::Deposit { year, out: file } => {
                    let d = bookkeeping::deposit_cmd(&ctl, &e, year, &file).await?;
                    out::emit(&d, bookkeeping::files_text)?;
                    return Ok(finding(d.checks.is_empty()));
                }
                FinanceCmd::Export { year, out: dir } => {
                    let d = bookkeeping::export_cmd(&ctl, &e, year, &dir).await?;
                    out::emit(&d, bookkeeping::files_text)?;
                    return Ok(finding(d.checks.is_empty()));
                }
                FinanceCmd::Jurisdictions { code, fx_ecb } => {
                    let d = abroad::jurisdictions_cmd(&ctl, code.as_deref(), fx_ecb).await?;
                    out::emit(&d, abroad::jurisdictions_text)?;
                    return Ok(finding(d.alerts.is_empty()));
                }
                FinanceCmd::Submit { cmd } => {
                    let (what, certificate, test, dry_run) = match cmd {
                        SubmitCmd::Ustva {
                            period,
                            corrected,
                            certificate,
                            test,
                            dry_run,
                        } => (
                            bookkeeping::SubmitWhat::Ustva { period, corrected },
                            certificate,
                            test,
                            dry_run,
                        ),
                        SubmitCmd::Ebilanz {
                            year,
                            certificate,
                            test,
                            dry_run,
                        } => (
                            bookkeeping::SubmitWhat::Ebilanz { year },
                            certificate,
                            test,
                            dry_run,
                        ),
                    };
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let cert = certificate.as_deref();
                    let a = bookkeeping::submit(&ctl, &e, &what, cert, test, yes, dry_run).await?;
                    out::emit(&a, done)?;
                }
                FinanceCmd::Zm { quarter, csv } => {
                    let d = bookkeeping::zm_cmd(&ctl, &quarter, csv.as_deref()).await?;
                    out::emit(&d, bookkeeping::zm_text)?;
                    return Ok(finding(d.csv_error.is_none()));
                }
                FinanceCmd::Project {
                    months,
                    start,
                    new,
                    growth,
                    churn,
                    yearly,
                    fill,
                    vat,
                } => {
                    let share = |p: Option<f64>| p.map(|p| p / 100.0);
                    let o = finance::ProjectOverrides {
                        months,
                        start_subscribers: start,
                        new_per_month: new,
                        growth: share(growth),
                        churn: share(churn),
                        yearly_share: share(yearly),
                        fill: share(fill),
                        vat_permille: vat.map(|v| (v * 10.0).round() as u32),
                    };
                    let api = providers::Api::new(cfg.clone(), e.clone(), false);
                    let d = finance::project_cmd(&ctl, &api, &o).await?;
                    out::emit(&d, finance::project_text)?;
                }
                FinanceCmd::Post { dry_run } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = finance::post(&ctl, dry_run).await?;
                    out::emit(&a, done)?;
                }
                FinanceCmd::Filed {
                    kind,
                    period,
                    reference,
                    paid,
                    note,
                    input_vat,
                    special_prepayment,
                    corrected,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let args = finance::FiledArgs {
                        kind,
                        period,
                        reference,
                        paid,
                        note,
                        input_vat,
                        special_prepayment,
                        corrected,
                    };
                    let a = finance::filed(&ctl, &e, &args, yes, dry_run).await?;
                    out::emit(&a, done)?;
                }
                FinanceCmd::Settings {
                    oss_since,
                    taxation,
                    sell,
                    block,
                    register,
                    settlement_rate,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let args = finance::SettingsArgs {
                        oss_since,
                        taxation,
                        sell,
                        block,
                        register,
                        settlement_rate,
                    };
                    let a = finance::set_settings(&ctl, &args, yes, dry_run).await?;
                    out::emit(&a, done)?;
                }
            }
        }
        Cmd::Authority { cmd } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            match cmd {
                AuthorityCmd::List { all } => {
                    let d = authority::list_doc(&ctl, all).await?;
                    out::emit(&d, authority::list_text)?;
                }
                AuthorityCmd::Show { id } => {
                    let d = authority::show_doc(&ctl, id).await?;
                    out::emit(&d, authority::show_text)?;
                }
                AuthorityCmd::Add {
                    authority: who,
                    legal_basis,
                    scope,
                    deadline,
                    gag_order,
                    notes,
                    received,
                    dry_run,
                } => {
                    let o = authority::AddOpts {
                        authority: who,
                        legal_basis,
                        scope,
                        deadline,
                        gag_order,
                        notes,
                        received,
                    };
                    let a = authority::add(&ctl, &o, dry_run).await?;
                    let line = |a: &Action| format!("request #{} recorded\n", a.result["id"]);
                    out::emit(&a, |a| action_text(a, line))?;
                }
                AuthorityCmd::Respond {
                    id,
                    decision,
                    provided,
                    notes,
                    dry_run,
                } => {
                    live_guard_unless(&cfg, dry_run, &e, yes).await?;
                    let a = authority::respond(
                        &ctl,
                        id,
                        &decision,
                        &provided,
                        notes.as_deref(),
                        yes,
                        dry_run,
                    )
                    .await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
            }
        }
        Cmd::Audit { days, action } => {
            let e = env_of(&cfg, &env)?;
            let ctl = ctl_for(&cfg, &e).await?;
            let d = audit::audit(&ctl, days, action.as_deref()).await?;
            out::emit(&d, audit::audit_text)?;
        }
        Cmd::Alerts { cmd } => {
            let e = env_of(&cfg, &env)?;
            match cmd {
                AlertsCmd::Rules => {
                    let d = alerts::RulesDoc {
                        rules: alerts::rules(),
                    };
                    out::emit(&d, |d| alerts::rules_text(&d.rules))?;
                }
                AlertsCmd::List { days } => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    let d = alerts::list(&ctl, &cfg, &e, days).await?;
                    out::emit(&d, alerts::alerts_text)?;
                }
                AlertsCmd::Test { direct } => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    let http = testing::http_client();
                    let a = alerts::test(&ctl, &cfg, &e, &http, direct).await?;
                    out::emit(&a, |a| {
                        action_text(a, |a| {
                            let mut t = format!("{}\n", a.summary);
                            match a.result["sent_from_here"].as_bool() {
                                Some(true) => t.push_str("sent from here: a channel took it\n"),
                                Some(false) => t.push_str("sent from here: no channel took it\n"),
                                None => {}
                            }
                            t
                        })
                    })?;
                }
                AlertsCmd::Mute {
                    class,
                    duration,
                    node,
                    block,
                } => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    let a = alerts::mute(&ctl, &class, &duration, node, block).await?;
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                AlertsCmd::Unmute { class, node, block } => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    let a = alerts::unmute(&ctl, &class, node, block).await?;
                    out::emit(&a, |a| format!("{}\n", a.summary))?;
                }
                AlertsCmd::Resolve { key, dry_run } => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    let a = alerts::resolve(&ctl, &key, dry_run).await?;
                    out::emit(&a, |a| action_text(a, out::done_line))?;
                }
                AlertsCmd::Silence { cmd } => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    match cmd {
                        SilenceCmd::Add {
                            matchers,
                            duration,
                            reason,
                            author,
                        } => {
                            let a =
                                alerts::silence_add(&ctl, &matchers, &duration, &reason, author)
                                    .await?;
                            out::emit(&a, |a| format!("{}\n", a.summary))?;
                        }
                        SilenceCmd::List => {
                            let d = alerts::silence_list(&ctl).await?;
                            out::emit(&d, alerts::silences_text)?;
                        }
                        SilenceCmd::Expire { id } => {
                            let a = alerts::silence_expire(&ctl, id).await?;
                            out::emit(&a, |a| format!("{}\n", a.summary))?;
                        }
                    }
                }
            }
        }
        Cmd::Trace { request_id } => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            let d = ops.trace_doc(&request_id).await?;
            out::emit(&d, ops::trace_text)?;
        }
        Cmd::Locate { cmd } => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            match cmd {
                locate::LocateCmd::Object {
                    bucket,
                    key,
                    cluster,
                } => {
                    let d = locate::object(&ops, &cluster, &bucket, &key).await?;
                    let copy_missing =
                        matches!(d.offsite.as_ref().map(|o| o.present), Some(Some(false)));
                    let ok = d.summary.ok() && !copy_missing;
                    out::emit(&d, locate::object_text)?;
                    return Ok(finding(ok));
                }
                locate::LocateCmd::Chunk { chunk, cluster } => {
                    let d = locate::chunk(&ops, &cluster, &chunk).await?;
                    let ok = d.chunk.whole && d.chunk.spread.rule_kept;
                    out::emit(&d, locate::chunk_text)?;
                    return Ok(finding(ok));
                }
                locate::LocateCmd::Disk {
                    node,
                    disk,
                    limit,
                    after_pg,
                    after_chunk,
                    after_pos,
                    cluster,
                } => {
                    let after = locate::DiskAfter {
                        pg: after_pg,
                        chunk: after_chunk,
                        pos: after_pos,
                    };
                    let d = locate::disk(&ops, &cluster, &node, &disk, limit, after).await?;
                    out::emit(&d, locate::disk_text)?;
                }
            }
        }
        Cmd::Watch { dry_run, interval } => {
            let ops = ops_for(&cfg, &env_of(&cfg, &env)?).await?;
            let mut failures = 0u32;
            loop {
                let o = match ops.watch_once(dry_run).await {
                    Ok(o) => {
                        failures = 0;
                        o
                    }
                    // the native watcher keeps paging through a Turso blip (M7)
                    Err(e) if interval.is_some() => {
                        failures += 1;
                        let wait = out::loop_failed("watch", failures, e)?;
                        if crate::ctx::sleep(wait).await {
                            return Ok(crate::ctx::CANCELLED);
                        }
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let doc = ops::watch_doc(&o);
                let text = format!(
                    "{}: {} open page(s), {} opened, {} resolved, {} notice(s) due, {} held; status {}\n",
                    azlin_proto::time::rfc3339(azinit::util::now()),
                    o.open.len() + o.opened.len(),
                    o.opened.len(),
                    o.resolved.len(),
                    o.notices.len(),
                    o.held,
                    o.status["status"]
                );
                match interval {
                    Some(_) if out::json() => out::line(&doc)?,
                    _ => out::emit(&doc, |_| text)?,
                }
                let Some(secs) = interval else { break };
                // a cancelled watch ends between rounds
                if crate::ctx::sleep(std::time::Duration::from_secs(secs.max(5))).await {
                    return Ok(crate::ctx::CANCELLED);
                }
            }
        }
        Cmd::NodeConfig { key, value } => {
            let e = env_of(&cfg, &env)?;
            let (key, value) = match (key, value) {
                (Some(k), Some(v)) => (k, v),
                (None, None) => {
                    let ctl = ctl_for(&cfg, &e).await?;
                    let rows = ctl
                        .client
                        .query(
                            "select key, value, version, sig is not null as signed from node_config order by key",
                            vec![],
                        )
                        .await?;
                    let d = control::config_list(&rows);
                    out::emit(&d, control::config_list_text)?;
                    return Ok(0);
                }
                _ => {
                    let why = "node-config takes a key and its value, or nothing (the list)";
                    return Err(out::err(out::USAGE, why));
                }
            };
            // every node reads it on its next poll
            live_guard(&cfg, &e, yes).await?;
            let ctl = ctl_for(&cfg, &e).await?;
            ctl.node_config_set(&key, &value).await?;
            let a = done(
                "node-config",
                format!("node_config {key} = {value}"),
                json!({"key": key, "value": value}),
            );
            out::emit(&a, |a| format!("{}\n", a.summary))?;
        }
    }
    Ok(0)
}

async fn test_e2e(
    processes: bool,
    no_up: bool,
    keep: bool,
    only: Vec<String>,
) -> anyhow::Result<i32> {
    // a misspelled `--only` ran nothing and exited 0 (TESTREVIEW27 an_only_that_matches_nothing_fails)
    const SUITES: [&str; 11] = [
        "azdrive",
        "metadata",
        "multipart",
        "token",
        "shares",
        "archive",
        "isolation",
        "burglar",
        "aws",
        "rclone",
        "images",
    ];
    let unknown: Vec<&String> = only
        .iter()
        .filter(|o| !SUITES.contains(&o.as_str()))
        .collect();
    anyhow::ensure!(
        unknown.is_empty(),
        "--only {unknown:?}: no such suite; the suites are {}",
        SUITES.join(", ")
    );
    let started_here = dev::started_here(no_up)?;
    if started_here {
        dev::up(dev::UpOpts {
            processes,
            nodes: 0,
            layout: "2+1".into(),
            no_token: false,
            fast_raft: true,
            disks_per_node: 2,
            extra_node_args: vec![],
            fault_proxy: false,
            canary_release: Some("v99.0.0".into()),
            target: None,
            store: None,
        })
        .await?;
    }
    let d = dev::load_dev()?;
    let t = dev_target(&d, "d_e2e")?;
    let want = |name: &str| only.is_empty() || only.iter().any(|o| o == name);
    let mut suites = Vec::new();
    // a suite of the token server's against an environment without one fails, not vanishes
    let no_token = |name: &str| {
        let mut s = testing::Suite::new(&format!("e2e/{name}"));
        s.add(
            "the environment has a token server",
            std::time::Instant::now(),
            Err("none: `azctl dev up` without --no-token".into()),
        );
        s
    };
    say!("== e2e against {} ({} nodes)", t.endpoint, t.nodes.len());
    if want("azdrive") {
        suites.push(testing::e2e::azdrive_profile(&t).await);
    }
    if want("metadata") {
        suites.push(testing::e2e::metadata_repo_profile(&t).await);
    }
    if want("multipart") {
        suites.push(testing::e2e::multipart_profile(&t).await);
    }
    if want("token") {
        match &t.token_url {
            Some(u) => suites.push(testing::e2e::token_flow(&t, u).await),
            None => suites.push(no_token("token")),
        }
    }
    if want("shares") {
        match &t.token_url {
            Some(u) => suites.push(testing::e2e::share_flow(&t, u).await),
            None => suites.push(no_token("shares")),
        }
    }
    if want("archive") {
        match &t.token_url {
            Some(u) => suites.push(testing::e2e_archive::archive_cycle(&d, &t, u).await),
            None => suites.push(no_token("archive")),
        }
    }
    if want("isolation") {
        match &t.token_url {
            Some(u) => suites.push(testing::isolation::suite(&t, u, &dev::dev_ctl(&d)).await),
            None => suites.push(no_token("isolation")),
        }
    }
    if want("burglar") {
        match &t.token_url {
            Some(u) => suites.push(testing::burglar::suite(&t, u).await),
            None => suites.push(no_token("burglar")),
        }
    }
    if want("aws") {
        suites.push(testing::e2e::aws_cli(&t).await);
    }
    if want("rclone") {
        suites.push(testing::e2e::rclone(&t).await);
    }
    if want("images") {
        suites.push(testing::image_store::suite(&dev::dev_ctl(&d)).await);
    }
    let code = testing::summary(&suites);
    if started_here && !keep {
        dev::down(true).await?;
    }
    Ok(code)
}

/// A test target for the running dev environment, with rw credentials under `drive`.
fn dev_target(d: &dev::DevJson, drive: &str) -> anyhow::Result<testing::Target> {
    // every suite made from here names the ways this environment differs from production
    testing::announce_shape(d);
    let creds = dev::dev_creds(d, &d.test_bucket, drive, azlin_proto::creds::Perms::Rw)?;
    Ok(testing::Target {
        endpoint: d.endpoint.clone(),
        nodes: d
            .nodes
            .iter()
            .map(|n| format!("http://127.0.0.1:{}", n.s3))
            .collect(),
        bucket: d.test_bucket.clone(),
        client: azlin_proto::s3req::S3Client::new(&d.endpoint, &d.test_bucket, &creds),
        http: testing::http_client(),
        now: azinit::util::now,
        token_url: Some(d.token_url.clone()),
    })
}

/// `azctl test soak`: the environment (started here as stage 0 unless --no-up), the soak, its
/// report.
async fn test_soak(
    o: testing::soak::SoakOpts,
    report: Option<std::path::PathBuf>,
    no_up: bool,
    keep: bool,
) -> anyhow::Result<i32> {
    let started_here = dev::started_here(no_up)?;
    if started_here {
        stage0_env();
        dev::up(dev::UpOpts {
            processes: true,
            nodes: 1,
            layout: "4+2".into(),
            no_token: false,
            fast_raft: true,
            disks_per_node: 12,
            extra_node_args: vec![],
            fault_proxy: false,
            canary_release: None,
            target: None,
            store: None,
        })
        .await?;
    }
    let d = dev::load_dev()?;
    let target = dev_target(&d, "d_soak")?;
    let view = testing::dev_helpers::DevView::load()?;
    // the soak runs the v1 store as stage 0 runs it
    match testing::chaos_v1::bootstrap_stage0(&view).await {
        Ok(what) => say!("== stage 0: {what}"),
        Err(e) => say!("== stage 0 not reached ({e}): the soak runs what the stack has"),
    }
    let proxy = testing::dev_helpers::Proxy::from_dev(&view);
    let res = std::sync::Arc::new(testing::invariants::Resources::default());
    say!(
        "== soak against {} ({} nodes): {} min, seed {}, {} faults per hour{}",
        target.endpoint,
        view.nodes.len(),
        o.minutes,
        o.seed,
        if o.faults { o.faults_per_hour } else { 0 },
        if o.heavy { ", heavy load" } else { "" }
    );
    let (suite, rep) = testing::soak::run(&view, &target, proxy, res, &o).await;
    say!("{}", testing::soak::text(&rep));
    if let Some(path) = report {
        std::fs::write(&path, serde_json::to_vec_pretty(&rep)?)?;
    }
    let code = testing::summary(&[suite]);
    if started_here && !keep {
        dev::down(true).await?;
    }
    Ok(code)
}

struct ChaosOpts {
    processes: bool,
    scenario: Option<String>,
    random: bool,
    minutes: u64,
    seed: u64,
    quick: bool,
    /// The v1 store's catalogue ([`testing::chaos_v1`]).
    store: bool,
    layout: String,
    fault_proxy: bool,
    no_up: bool,
    keep: bool,
}

/// What a stack the v1 tests start gets, as stage 0 runs: the metadata group on an SSD of its own.
/// `dev up` gives a stage 0 node its off-site target itself (the WebDAV stand-in, whose faults
/// the off-site scenarios set on 127.0.0.1:8798).
fn stage0_env() {
    crate::ctx::set_var(dev::DEV_META_SSD_ENV, "1");
}

async fn test_chaos(o: ChaosOpts) -> anyhow::Result<i32> {
    use testing::chaos;
    // a regression scenario of an open REVIEW27 finding is pending until its fix lands: reported
    // as the catalogue reports a pending scenario, without bringing an environment up for it
    if let Some(name) = o.scenario.as_deref() {
        if let Some(why) = testing::chaos_v1::review27::open(name) {
            let mut suite = testing::Suite::new(&format!("chaos-store/{name}"));
            suite.pending_for(
                "the environment has what the scenario needs",
                testing::proof::Unrun::OpenReview27,
                &format!("pending: {why}"),
            );
            return Ok(testing::summary(&[suite]));
        }
    }
    let started_here = dev::started_here(o.no_up)?;
    // the v1 store starts at stage 0: one server, 4+2 over its 12 disks
    let v1_scenario = o
        .scenario
        .as_deref()
        .is_some_and(|n| testing::chaos_v1::find(n).is_some());
    let v1 = o.store || v1_scenario;
    // a scenario of the production layout keeps the metadata group on the first data disk
    let no_ssd = o
        .scenario
        .as_deref()
        .is_some_and(testing::chaos_v1::review27::without_meta_ssd);
    if started_here && v1 && !no_ssd {
        stage0_env();
    }
    if started_here {
        dev::up(dev::UpOpts {
            processes: o.processes,
            nodes: if v1 { 1 } else { 0 },
            layout: if v1 { "4+2".into() } else { o.layout.clone() },
            no_token: false,
            // the test timing (150 ms heartbeat), except for a scenario whose fault is slower than
            // that: its own environment runs the Raft timing of a release
            fast_raft: chaos::fast_raft_for(o.scenario.as_deref()),
            disks_per_node: if v1 { 12 } else { 2 },
            extra_node_args: vec![],
            fault_proxy: o.fault_proxy
                || o.scenario
                    .as_deref()
                    .is_some_and(testing::chaos_v1::needs_proxy),
            canary_release: None,
            target: None,
            store: None,
        })
        .await?;
    }
    let mut d = dev::load_dev()?;
    let target = dev_target(&d, "d_chaos")?;
    let view = testing::dev_helpers::DevView::load()?;
    let res = std::sync::Arc::new(testing::invariants::Resources::default());
    let sampler = res.spawn_sampler(view.clone());
    let proxy = testing::dev_helpers::Proxy::from_dev(&view);
    let with_proxy = proxy.is_some();
    let mut cx = chaos::Ctx {
        dev: view,
        target,
        res,
        quick: o.quick,
        proxy,
        v1,
    };
    if v1 {
        // stage 0 as an operator brings it up: burned-in disks, the server confirmed, the map.
        // Not reached, the run fails: its scenarios would all stay pending and the run read green
        // with nothing run (TESTREVIEW27 store_run_fails_without_stage0)
        let mut setup = testing::Suite::new("chaos-store/setup");
        setup
            .run_text("stage 0 is reached", || {
                testing::chaos_v1::bootstrap_stage0(&cx.dev)
            })
            .await;
        // a scenario of stage 1' run on its own grows the environment to three servers first
        let stage1 = o
            .scenario
            .as_deref()
            .and_then(testing::chaos_v1::find)
            .is_some_and(|s| s.stage == testing::chaos_v1::Stage::OnePrime);
        if stage1 && cx.dev.nodes.len() < 3 {
            setup
                .run_text("stage 1' is reached", || {
                    testing::chaos_v1::bootstrap_stage1(&cx.dev)
                })
                .await;
            cx.dev = testing::dev_helpers::DevView::load()?;
            // the targets of the scenarios know the three servers, not only the first
            d = dev::load_dev()?;
        }
        let mut pending_suites = Vec::new();
        let names: Vec<&'static str> = match &o.scenario {
            Some(name) => testing::chaos_v1::find(name)
                .map(|s| vec![s.name])
                .ok_or_else(|| anyhow::anyhow!("unknown scenario {name}; see --list"))?,
            None => {
                let (run, pending) = testing::chaos_v1::plan(&cx.dev, o.quick).await;
                // a scenario the run leaves out is a pending check of its own: it fails the run
                // unless its reason is allowed (ARCH27 RF11: they were only printed)
                for (name, wait) in &pending {
                    let mut suite = testing::Suite::new(&format!("chaos-store/{name}"));
                    wait.record(&mut suite);
                    pending_suites.push(suite);
                }
                run
            }
        };
        say!(
            "== store chaos against {} ({} nodes, {} scenarios)",
            cx.target.endpoint,
            cx.dev.nodes.len(),
            names.len()
        );
        if names.is_empty() {
            setup.add(
                "the run has scenarios to run",
                std::time::Instant::now(),
                Err("none: every scenario is pending".into()),
            );
        }
        let mut suites = vec![setup];
        suites.extend(pending_suites);
        for name in names {
            cx.target = dev_target(&d, "d_chaos")?;
            suites.push(testing::chaos_v1::run_scenario(&cx, name).await);
        }
        sampler.abort();
        let code = testing::summary(&suites);
        if started_here && !o.keep {
            dev::down(true).await?;
        }
        return Ok(code);
    }
    let names: Vec<&'static str> = match (&o.scenario, o.random) {
        (Some(name), _) => {
            let s = chaos::CATALOGUE
                .iter()
                .find(|s| s.name == name)
                .ok_or_else(|| anyhow::anyhow!("unknown scenario {name}; see --list"))?;
            anyhow::ensure!(!s.needs_proxy || with_proxy, "{name} needs `--fault-proxy`");
            vec![s.name]
        }
        (None, true) => chaos::schedule(o.seed, o.minutes, with_proxy),
        (None, false) if o.quick => chaos::quick_list(with_proxy),
        (None, false) => chaos::CATALOGUE
            .iter()
            .filter(|s| with_proxy || !s.needs_proxy)
            .map(|s| s.name)
            .collect(),
    };
    // the network scenarios a run without the fault proxy leaves out are pending checks, not
    // silently missing ones (ARCH27 RF11)
    let left_out: Vec<testing::Suite> = if with_proxy || o.scenario.is_some() || o.random {
        Vec::new()
    } else {
        chaos::CATALOGUE
            .iter()
            .filter(|s| s.needs_proxy && (!o.quick || s.quick))
            .map(|s| {
                let mut suite = testing::Suite::new(&format!("chaos/{}", s.name));
                suite.pending(
                    "the environment has what the scenario needs",
                    "pending: needs the fault proxy (`dev up --fault-proxy`)",
                );
                suite
            })
            .collect()
    };
    say!(
        "== chaos against {} ({} nodes, layout {}, {} scenarios{}{})",
        cx.target.endpoint,
        cx.dev.nodes.len(),
        d.layout,
        names.len(),
        if o.random {
            format!(", seed {}", o.seed)
        } else {
            String::new()
        },
        if with_proxy { ", fault proxy" } else { "" }
    );
    let mut suites = left_out;
    for name in names {
        // fresh credentials: a scenario may rotate the token master (the old generation's die
        // after the dev overlap)
        cx.target = dev_target(&d, "d_chaos")?;
        suites.push(chaos::run_scenario(&cx, name).await);
    }
    sampler.abort();
    let code = testing::summary(&suites);
    if started_here && !o.keep {
        dev::down(true).await?;
    }
    Ok(code)
}
