//! `azctl` (the `ctl` role, D14): every operator workflow. `azctl <command>` and `azctl ctl <command>` are
//! the same; `azctl init` (when not PID 1) is the interactive first-time setup.

pub mod build;
pub mod config;
pub mod control;
pub mod dev;
pub mod fleet;
pub mod incident;
pub mod inputs;
pub mod keychain;
pub mod ops;
pub mod overflow;
pub mod providers;
pub mod release;
pub mod secrets;
pub mod sites;
pub mod testing;
pub mod trial;
pub mod verify;
pub mod vm;
pub mod voucher;

#[cfg(test)]
mod json_tests;

use clap::{Parser, Subcommand};

use self::config::CtlConfig;
use self::control::Ctl;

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
    /// The local environment: `dev up --processes`, `dev down`, `dev status`, `dev logs`.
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
        #[arg(long)]
        target: Vec<String>,
    },
    /// Revoke a drive or a member at once (nodes poll revocations).
    Revoke {
        drive: String,
        #[arg(long)]
        member: Option<String>,
    },
    /// Set a runtime knob nodes read on each poll (§7.7 rule 8), e.g. `delete_rate_per_10s 2000`.
    NodeConfig { key: String, value: String },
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
    /// A node's disks at runtime (§7.14): status, evacuate one to pull it, rebalance, pick up a new one.
    Disk {
        #[command(subcommand)]
        cmd: DiskCmd,
    },
    /// Repair progress and ETA per node of a block.
    Repair { block: String },
    /// Fill per block vs the 40 / 50 / 85 % thresholds and the date to order the next block.
    Capacity,
    /// Content reports (DSA): list the open ones, decide one.
    Reports {
        #[command(subcommand)]
        cmd: Option<ReportsCmd>,
    },
    /// Find a request id (`<node>-<seq>`) in the node's events and live ring.
    Trace { request_id: String },
    /// The watcher, natively: evaluate the paging rules once (or every --interval seconds).
    Watch {
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        interval: Option<u64>,
    },
    /// The secrets repo (D26): age-encrypted YAML per environment, your identity in the keychain.
    Secrets {
        #[command(subcommand)]
        cmd: SecretsCmd,
    },
    /// Hetzner's view next to ours.
    Hetzner {
        #[command(subcommand)]
        cmd: HetznerCmd,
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
    /// Releases (§16.2): prepare (commit the local build's sums), sign, publish, keygen.
    Release {
        #[command(subcommand)]
        cmd: ReleaseCmd,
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
pub enum SecretsCmd {
    /// Your age identity (keychain + printed backup) and the repo layout; `--local` without a remote.
    Init {
        #[arg(long)]
        local: bool,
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
        value: String,
    },
    List,
    /// Install the token server's secrets into the Worker (`push token-server --env live`).
    Push {
        what: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// A new value for what ctl mints itself (token-master); provider keys rotate at the provider.
    Rotate {
        name: String,
    },
    AddRecipient {
        pubkey: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum HetznerCmd {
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
}

#[derive(Subcommand, Debug)]
pub enum ReleaseCmd {
    /// Commit `releases/<tag>/SHA256SUMS` of the local build and tag it.
    Prepare { tag: String },
    /// Sign the local build (`AZLIN_RELEASE_KEY` in CI; `--offline` from the secrets repo; `--dev`).
    Sign {
        #[arg(long)]
        offline: bool,
        #[arg(long)]
        dev: bool,
    },
    /// Upload the signed build to the releases bucket and R2, write the Turso release record.
    Publish {
        tag: String,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        offline: bool,
    },
    /// Print a new Ed25519 release key pair (base64); the private half goes to `gh secret set`.
    Keygen,
}

#[derive(Subcommand, Debug)]
pub enum TrialCmd {
    Report,
}

#[derive(Subcommand, Debug)]
pub enum VoucherCmd {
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
    },
    /// Lift the halt.
    Resume,
    /// Desired against running release per node, the halt flag, recent rollout actions.
    Status,
}

#[derive(Subcommand, Debug)]
pub enum IncidentCmd {
    /// One drive's recent lockdowns, restores, member changes, revocations and node events.
    Drive { id: String },
}

#[derive(Subcommand, Debug)]
pub enum LinkCmd {
    /// Block a public link (and the object it maps to); nodes refuse it on their next poll.
    Block {
        link_id: String,
        #[arg(long, default_value = "notice (DSA Art. 16)")]
        reason: String,
        /// The content report this acts on, if any.
        #[arg(long)]
        report: Option<i64>,
    },
    /// Lift the block(s) on a link.
    Unblock { link_id: String },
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
        /// The external S3 endpoint (B2: https://s3.eu-central-003.backblazeb2.com).
        #[arg(long)]
        endpoint: String,
        #[arg(long)]
        bucket: String,
        #[arg(long)]
        access_key: String,
        #[arg(long)]
        secret_key: String,
        #[arg(long, default_value = "cx32")]
        server_type: String,
        #[arg(long, default_value = "fsn1")]
        location: String,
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
pub enum ReportsCmd {
    /// All reports, newest first.
    All,
    /// Decide a report: `--block` blocks the reported link (Art. 16-17).
    Decide {
        id: i64,
        decision: String,
        #[arg(long)]
        block: bool,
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
pub enum SiteCmd {
    /// Register a site: a Hetzner location or our own rack, with the image its servers boot.
    Create {
        #[arg(long)]
        name: String,
        /// hetzner-robot | hetzner-cloud | own
        #[arg(long, default_value = "hetzner-robot")]
        provider: String,
        #[arg(long)]
        location: Option<String>,
        /// The image target for servers at this site (sx65, cloud-x86, generic-x86, ...).
        #[arg(long, default_value = "sx65")]
        target: String,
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
        #[arg(long)]
        target: Option<String>,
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
    /// No new buckets at this site; --move moves its buckets to the best other block, --finish deletes the old copies.
    Drain {
        name: String,
        #[arg(long = "move")]
        do_move: bool,
        #[arg(long)]
        finish: bool,
    },
    Undrain {
        name: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum DiskCmd {
    /// The node's disks: fill, failed, evacuating, evacuations and the last rebalance.
    Status { node: String },
    /// Move every piece off a disk so it can be pulled (progress in `disk status`).
    Evacuate { node: String, disk: String },
    /// Spread the pieces over the disks evenly (after adding a disk).
    Rebalance { node: String },
    /// Pick up disks that appeared since boot (`azlin-data*` labels; init mounts them).
    Rescan { node: String },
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
    /// Seal the block secrets for the current and the next epoch (run monthly, or by cron).
    SecretRotate {
        #[arg(long)]
        block: String,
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
        #[arg(long)]
        secret_key: String,
    },
    /// Order servers at Hetzner (§7.9): lists matching products, asks, orders, waits.
    Order {
        #[arg(long = "type", default_value = "sx65-2")]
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
    /// Provision a Hetzner server into a block slot: node add, rescue, reset, the script, /health.
    Provision {
        /// Robot server number; with --cloud, the name of the Cloud server to create.
        server: String,
        /// Create a Hetzner Cloud server of this type (cx32, ccx23, ...) instead of using a Robot server.
        #[arg(long)]
        cloud: Option<String>,
        /// Cloud location for --cloud.
        #[arg(long, default_value = "fsn1")]
        location: String,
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
        image_url: Option<String>,
        #[arg(long)]
        data_disk: Vec<String>,
        #[arg(long)]
        ssh_key: Option<String>,
        /// The site the server stands at (its target is the default image).
        #[arg(long)]
        site: Option<String>,
        /// The image to write (default: the site's, else sx65 / cloud-x86).
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Move a node to another server keeping its identity (§7.14); --keep-data keeps the moved disks' contents.
    Move {
        node: String,
        /// Robot server number; with --cloud, the name of the Cloud server to create.
        new_server: String,
        #[arg(long)]
        cloud: Option<String>,
        #[arg(long, default_value = "fsn1")]
        location: String,
        #[arg(long)]
        site: Option<String>,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        ip: Option<String>,
        #[arg(long)]
        ipv6: Option<String>,
        #[arg(long)]
        image_url: Option<String>,
        #[arg(long)]
        data_disk: Vec<String>,
        /// The data disks were moved or copied (labels azlin-data*): no mkfs, the node catches up from the log.
        #[arg(long)]
        keep_data: bool,
        #[arg(long)]
        ssh_key: Option<String>,
        #[arg(long)]
        cancel_old: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Record which site a node stands at and which image it boots.
    SetSite {
        node: String,
        #[arg(long)]
        site: Option<String>,
        #[arg(long)]
        target: Option<String>,
    },
    /// Robot reset by node name (software, `--hard` for hardware).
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
        /// A Turso token for the node (Turso Cloud); local sqld tokens are minted by ctl.
        #[arg(long)]
        token: Option<String>,
        #[arg(long)]
        site: Option<String>,
        #[arg(long)]
        target: Option<String>,
    },
    List,
}

#[derive(Subcommand, Debug)]
pub enum BucketCmd {
    /// Move a bucket to another block (§7.10): copy, switch, redirect; `--finish` deletes the old copy.
    Move {
        name: String,
        #[arg(long)]
        to: String,
        #[arg(long)]
        finish: bool,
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
        #[arg(long, default_value_t = 14)]
        retention_days: i64,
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
        #[arg(long)]
        retention_days: Option<i64>,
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
        #[arg(long, default_value = "rw")]
        perms: String,
        #[arg(long, default_value = "365d")]
        expires: String,
    },
    Revoke {
        id: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum DevCmd {
    Up {
        #[arg(long)]
        processes: bool,
        #[arg(long)]
        vms: bool,
        #[arg(long, default_value_t = 0)]
        nodes: u32,
        #[arg(long, default_value = "2+1")]
        layout: String,
        #[arg(long)]
        no_token: bool,
        #[arg(long)]
        fast_raft: bool,
        #[arg(long, default_value_t = 2)]
        disks_per_node: u32,
        /// Route cluster traffic through the fault proxy (`azctl proxy`) for partition tests.
        #[arg(long)]
        fault_proxy: bool,
        /// The last node reports this release (canary routing, D53).
        #[arg(long)]
        canary_release: Option<String>,
        /// VM mode: the kernel target (cloud-x86, sx65, qemu-arm64).
        #[arg(long)]
        target: Option<String>,
    },
    Down {
        #[arg(long)]
        wipe: bool,
    },
    Status,
    Logs {
        #[arg(long)]
        node: Option<String>,
        #[arg(long, default_value_t = 40)]
        lines: usize,
    },
    /// One node of the running environment: `stop` (SIGTERM; a VM loses power), `kill` (SIGKILL),
    /// `start` (with the arguments `up` gave it), `restart`.
    Node {
        action: String,
        name: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum TestCmd {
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
        /// Only these suites (azdrive, metadata, multipart, token, aws, rclone).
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
    /// The azul apps' own end-to-end suites (token, azcloud, azmail) against the running cluster.
    Gui {
        /// The azul checkout (else $AZUL_DIR, else ../azul next to this repository).
        #[arg(long)]
        azul: Option<String>,
        /// Only these suites (token, azcloud, azmail).
        #[arg(long)]
        only: Vec<String>,
    },
    /// Verify a published release (signature, bytes vs the local build) and run the suites against it.
    Release {
        tag: String,
        #[arg(long)]
        no_suites: bool,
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
    },
    /// The overflow block (remote-s3 against s3s-fs as the B2 stand-in) and bucket move.
    Overflow {
        #[arg(long)]
        processes: bool,
        #[arg(long)]
        no_up: bool,
    },
    /// The Hetzner / Cloudflare commands against the recorded fixtures (no live API).
    Providers {
        #[arg(long)]
        no_up: bool,
    },
    /// Every operator command against the dev environment: exit codes and a line of output each.
    Cli {
        #[arg(long)]
        no_up: bool,
    },
    /// The AzDrive client crate (`crates/azlin-client`) against the running environment (processes or `dev up --vms`).
    Client {
        /// Also run the "S3 over iroh" test (needs `azinit` and the crate built with the `iroh` feature).
        #[arg(long)]
        iroh: bool,
    },
    /// Boot every built kernel target in QEMU to /health, check size, config, DHCP, disks, power button.
    Kernel {
        /// cloud-x86, sx65, qemu-arm64 or all (default: every kernel present in out/).
        #[arg(long)]
        target: Vec<String>,
        #[arg(long)]
        keep: bool,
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
        #[arg(long)]
        json: bool,
    },
    /// Download and verify a kernel release and rewrite the pin everywhere (the daily job's PR).
    BumpKernel { version: Option<String> },
}

pub async fn main(args: Vec<String>) -> anyhow::Result<i32> {
    // `azctl ctl <command>` and `azctl <command>` are the same (any number of leading `ctl`).
    let args: Vec<String> = args.into_iter().skip_while(|a| a == "ctl").collect();
    let mut argv = vec!["azctl".to_string()];
    argv.extend(args);
    let cli = Cli::parse_from(argv);
    run(cli.cmd, cli.env, cli.yes).await
}

/// Live commands that change something ask once more (§7.13: the default environment is trial).
fn live_guard(env: &str, yes: bool) -> anyhow::Result<()> {
    if env == "live" && !yes {
        anyhow::ensure!(
            config::confirm("this is the LIVE environment; continue?", false)?,
            "cancelled"
        );
    }
    Ok(())
}

/// Suite outcomes go to `rollout_log` (`azctl trial report` counts them, §7.13); best effort.
async fn record_suite(action: &str, what: &str, code: i32) {
    let Ok(d) = dev::load_dev() else { return };
    let _ = dev::dev_ctl(&d)
        .rollout_log(
            "ctl",
            action,
            Some(&format!(
                "{what}: {}",
                if code == 0 { "ok" } else { "FAILED" }
            )),
        )
        .await;
}

/// The environment's control plane: the dev environment's local sqld (dev.json) or Turso.
fn ctl_for(cfg: &CtlConfig, env: &str) -> anyhow::Result<Ctl> {
    if dev::is_dev(env) {
        return Ok(dev::dev_ctl(&dev::load_dev()?));
    }
    Ctl::connect(cfg, env)
}

fn env_of(cfg: &CtlConfig, env: &Option<String>) -> String {
    env.clone().unwrap_or_else(|| cfg.env.clone())
}

async fn run(cmd: Cmd, env: Option<String>, yes: bool) -> anyhow::Result<i32> {
    let cfg = CtlConfig::load()?;
    match cmd {
        Cmd::Init { non_interactive } => {
            config::init_interactive(env, non_interactive).await?;
        }
        Cmd::Config { cmd } => match cmd {
            ConfigCmd::Show => {
                println!("{}", toml::to_string_pretty(&cfg)?);
                println!("# keychain: {}", keychain::describe());
            }
            ConfigCmd::Set { key, value } => {
                let mut c = cfg;
                c.set(&key, &value)?;
                c.save()?;
                println!("set {key}");
            }
        },
        Cmd::Schema {
            cmd: SchemaCmd::Apply,
        } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            let n = ctl.apply_schema().await?;
            let m = ctl.apply_migrations().await?;
            println!(
                "applied {n} statements ({m} column additions) to {} ({e})",
                ctl.url
            );
        }
        Cmd::Block { cmd } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            match cmd {
                BlockCmd::Create {
                    name,
                    endpoint,
                    layout,
                    backend,
                } => {
                    let (k, m) = control::parse_layout(&layout)?;
                    if e == "live"
                        && !config::confirm(
                            &format!("create block {name} ({k}+{m}) in LIVE?"),
                            yes,
                        )?
                    {
                        return Ok(1);
                    }
                    let (b, _) = ctl.block_create(&name, &endpoint, k, m, &backend).await?;
                    let master = ctl.token_master()?;
                    let epochs = ctl.block_secrets_rotate(&b, &master).await?;
                    println!(
                        "block {} id {} layout {k}+{m} endpoint {} secrets {:?}",
                        b.name, b.id, b.endpoint, epochs
                    );
                }
                BlockCmd::List => {
                    for b in ctl.blocks().await? {
                        println!(
                            "{:<6} id {:<3} {}+{} {:<10} {}",
                            b.name, b.id, b.k, b.m, b.backend, b.endpoint
                        );
                    }
                }
                BlockCmd::SecretRotate { block } => {
                    let b = ctl.block_by_name(&block).await?;
                    let master = ctl.token_master()?;
                    let epochs = ctl.block_secrets_rotate(&b, &master).await?;
                    println!("sealed epochs {epochs:?} for {}", b.name);
                }
                BlockCmd::RemoteSet {
                    block,
                    endpoint,
                    bucket,
                    access_key,
                    secret_key,
                } => {
                    live_guard(&e, yes)?;
                    let b = ctl.block_by_name(&block).await?;
                    anyhow::ensure!(b.backend == "remote-s3", "{block} is not a remote-s3 block");
                    let sealed =
                        azlin_proto::keys::seal_to_b64(&b.box_pubkey, secret_key.as_bytes())
                            .map_err(|e| anyhow::anyhow!("seal: {e}"))?;
                    let p = format!("remote_s3:{}:", b.id);
                    for (k, v) in [
                        ("endpoint", endpoint),
                        ("bucket", bucket),
                        ("access_key", access_key),
                        ("secret_sealed", sealed),
                    ] {
                        ctl.node_config_set(&format!("{p}{k}"), &v).await?;
                    }
                    println!(
                        "remote backend of {block} set (the nodes pick it up on their next poll)"
                    );
                }
                BlockCmd::Order {
                    server_type,
                    locations,
                    count,
                    uplink_10g,
                    ssh_key,
                    dry_run,
                } => {
                    live_guard(&e, yes)?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    let ids = providers::block_order(
                        &api,
                        &server_type,
                        &locations,
                        count,
                        uplink_10g,
                        ssh_key.as_deref(),
                        yes,
                    )
                    .await?;
                    ctl.rollout_log("ctl", "block-order", Some(&ids.join(",")))
                        .await?;
                    println!("transactions: {}", ids.join(", "));
                }
            }
        }
        Cmd::Node { cmd } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            match cmd {
                NodeCmd::Add {
                    block,
                    slot,
                    name,
                    cluster_addr,
                    public_url,
                    ipv4,
                    ipv6,
                    out,
                    control_url,
                    data_dir,
                    token,
                    site,
                    target,
                } => {
                    let b = ctl.block_by_name(&block).await?;
                    let key = ctl.block_key(&block)?;
                    let (node, toml) = ctl
                        .node_add(
                            &b,
                            &key,
                            slot,
                            &name,
                            &cluster_addr,
                            &public_url,
                            ipv4.as_deref(),
                            ipv6.as_deref(),
                            token,
                            Default::default(),
                            data_dir,
                            control_url,
                            Default::default(),
                        )
                        .await?;
                    if site.is_some() || target.is_some() {
                        sites::node_set_site(&ctl, &name, site.as_deref(), target.as_deref())
                            .await?;
                    }
                    let path = out.unwrap_or_else(|| format!("node-{name}.toml"));
                    std::fs::write(&path, toml.to_toml())?;
                    println!("node {} id {} slot {} -> {path} (keep it secret: it holds the seed and the Turso token)", node.name, node.id, node.slot);
                }
                NodeCmd::Provision {
                    server,
                    cloud,
                    location,
                    block,
                    slot,
                    name,
                    ip,
                    ipv6,
                    image_url,
                    data_disk,
                    ssh_key,
                    site,
                    target,
                    dry_run,
                } => {
                    live_guard(&e, yes)?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    fleet::provision(
                        &cfg,
                        &e,
                        &ctl,
                        &api,
                        fleet::ProvisionOpts {
                            server,
                            cloud,
                            location,
                            block,
                            slot,
                            name,
                            ip,
                            ipv6,
                            image_url,
                            data_disks: data_disk,
                            ssh_key,
                            site,
                            target,
                            dry_run,
                            yes,
                        },
                    )
                    .await?;
                }
                NodeCmd::Move {
                    node,
                    new_server,
                    cloud,
                    location,
                    site,
                    target,
                    ip,
                    ipv6,
                    image_url,
                    data_disk,
                    keep_data,
                    ssh_key,
                    cancel_old,
                    dry_run,
                } => {
                    live_guard(&e, yes)?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    let ops = ops::Ops::new(cfg.clone(), e.clone())?;
                    sites::node_move(
                        &cfg,
                        &e,
                        &ops,
                        &api,
                        sites::MoveOpts {
                            node,
                            new_server,
                            cloud,
                            location,
                            site,
                            target,
                            ip,
                            ipv6,
                            image_url,
                            data_disks: data_disk,
                            keep_data,
                            ssh_key,
                            cancel_old,
                            dry_run,
                            yes,
                        },
                    )
                    .await?;
                }
                NodeCmd::SetSite { node, site, target } => {
                    sites::node_set_site(&ctl, &node, site.as_deref(), target.as_deref()).await?;
                    println!(
                        "{node}: site {} target {}",
                        site.unwrap_or_else(|| "(unchanged)".into()),
                        target.unwrap_or_else(|| "(unchanged)".into())
                    );
                }
                NodeCmd::Reset {
                    node,
                    hard,
                    dry_run,
                } => {
                    live_guard(&e, yes)?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    fleet::reset(&ctl, &api, &node, hard, yes).await?;
                }
                NodeCmd::Rescue {
                    node,
                    ssh_key,
                    dry_run,
                } => {
                    live_guard(&e, yes)?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    fleet::rescue(&ctl, &api, &node, ssh_key.as_deref(), yes).await?;
                }
                NodeCmd::Replace {
                    old,
                    new_server,
                    cancel_old,
                    dry_run,
                } => {
                    live_guard(&e, yes)?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    fleet::replace(
                        &cfg,
                        &e,
                        &ctl,
                        &api,
                        &old,
                        &new_server,
                        cancel_old,
                        dry_run,
                        yes,
                    )
                    .await?;
                }
                NodeCmd::List => {
                    let statuses = ctl.statuses().await?;
                    for n in ctl.nodes(None).await? {
                        let st = statuses.iter().find(|s| s.node_id == n.id);
                        println!(
                            "{:<4} id {:<3} block {:<3} slot {} {:<22} {:<28} release {:<8} ready {} seen {}",
                            n.name,
                            n.id,
                            n.block_id,
                            n.slot,
                            n.cluster_addr,
                            n.public_url,
                            st.and_then(|s| s.release.clone()).unwrap_or("-".into()),
                            st.map(|s| s.ready).unwrap_or(false),
                            st.and_then(|s| s.reported_at).map(|t| azinit::util::human_secs(azinit::util::now() - t) + " ago").unwrap_or("never".into())
                        );
                    }
                }
            }
        }
        Cmd::Bucket { cmd } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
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
                            let ops = ops::Ops::new(cfg.clone(), e.clone())?;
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
                    println!(
                        "bucket {} on block {} quota {} canary {}",
                        bu.name,
                        b.name,
                        azinit::util::human_bytes(bu.quota_bytes as u64),
                        bu.canary
                    );
                }
                BucketCmd::List { block } => {
                    let bid = match block {
                        Some(b) => Some(ctl.block_by_name(&b).await?.id),
                        None => None,
                    };
                    for b in ctl.buckets(bid).await? {
                        println!(
                            "{:<30} block {:<3} quota {:<10} ro {} canary {} retention {}d{}",
                            b.name,
                            b.block_id,
                            azinit::util::human_bytes(b.quota_bytes as u64),
                            b.read_only,
                            b.canary,
                            b.retention_days,
                            b.deleted_at.map(|_| " DELETED").unwrap_or("")
                        );
                    }
                }
                BucketCmd::Set {
                    name,
                    read_only,
                    canary,
                    quota,
                    retention_days,
                } => {
                    let q = quota.map(|q| control::parse_size(&q)).transpose()?;
                    ctl.bucket_set(&name, read_only, canary, q, retention_days)
                        .await?;
                    println!("updated {name}");
                }
                BucketCmd::Move { name, to, finish } => {
                    live_guard(&e, yes)?;
                    fleet::bucket_move(&ctl, &name, &to, finish, yes).await?;
                }
                BucketCmd::Delete { name } => {
                    if !config::confirm(
                        &format!("mark bucket {name} deleted (purged after 30 days)?"),
                        yes,
                    )? {
                        return Ok(1);
                    }
                    ctl.bucket_delete(&name).await?;
                    println!("bucket {name} marked deleted");
                }
            }
        }
        Cmd::Key { cmd } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            match cmd {
                KeyCmd::Create {
                    bucket,
                    perms,
                    expires,
                } => {
                    let bu = ctl
                        .buckets(None)
                        .await?
                        .into_iter()
                        .find(|b| b.name == bucket)
                        .ok_or_else(|| anyhow::anyhow!("no bucket {bucket}"))?;
                    let b = ctl
                        .blocks()
                        .await?
                        .into_iter()
                        .find(|b| b.id == bu.block_id)
                        .ok_or_else(|| anyhow::anyhow!("block gone"))?;
                    let p = azlin_proto::creds::Perms::parse(&perms)
                        .ok_or_else(|| anyhow::anyhow!("perms rw|ro"))?;
                    let secs = azlin_proto::time::parse_duration_secs(&expires)
                        .ok_or_else(|| anyhow::anyhow!("bad duration"))?;
                    let (akid, secret) = ctl.key_create(&bu, &b, p, secs).await?;
                    println!("access_key_id={akid}\nsecret_access_key={secret}\n(shown once; nodes accept it after their next poll)");
                }
                KeyCmd::Revoke { id } => {
                    ctl.key_revoke(&id).await?;
                    println!("revoked {id}");
                }
            }
        }
        Cmd::Creds {
            bucket,
            drive,
            perms,
        } => {
            let e = env_of(&cfg, &env);
            let (ctl, block_id) = if dev::dev_json_path().exists() && env.is_none() {
                let d = dev::load_dev()?;
                (dev::dev_ctl(&d), d.block_id)
            } else {
                let ctl = ctl_for(&cfg, &e)?;
                let bu = ctl
                    .buckets(None)
                    .await?
                    .into_iter()
                    .find(|b| b.name == bucket)
                    .ok_or_else(|| anyhow::anyhow!("no bucket {bucket}"))?;
                (ctl, bu.block_id)
            };
            let master = ctl.token_master()?;
            let p = azlin_proto::creds::Perms::parse(&perms)
                .ok_or_else(|| anyhow::anyhow!("perms rw|ro"))?;
            let c = ctl.issue_creds(
                &master,
                block_id as u32,
                &bucket,
                &drive,
                p,
                Some("ctl".into()),
            );
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({"access_key_id": c.access_key_id, "secret_access_key": c.secret_access_key, "session_token": c.session_token, "expires_at": azlin_proto::time::rfc3339(c.expires_at)})
                )?
            );
        }
        Cmd::Dev { cmd } => match cmd {
            DevCmd::Up {
                processes,
                vms,
                nodes,
                layout,
                no_token,
                fast_raft,
                disks_per_node,
                fault_proxy,
                canary_release,
                target,
            } => {
                dev::up(dev::UpOpts {
                    processes: processes || !vms,
                    nodes,
                    layout,
                    no_token,
                    fast_raft,
                    disks_per_node,
                    extra_node_args: vec![],
                    fault_proxy,
                    canary_release,
                    target,
                })
                .await?;
            }
            DevCmd::Down { wipe } => dev::down(wipe).await?,
            DevCmd::Status => dev::status().await?,
            DevCmd::Logs { node, lines } => dev::logs(node.as_deref(), lines)?,
            DevCmd::Node { action, name } => dev::node(&action, &name)?,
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
                layout,
                no_dns,
                fault_proxy,
                no_up,
                keep,
            } => {
                if list {
                    testing::chaos::list();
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
                    layout,
                    fault_proxy,
                    no_up,
                    keep,
                })
                .await?;
                record_suite("test-chaos", &what, code).await;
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
            TestCmd::Release { tag, no_suites } => {
                let e = env_of(&cfg, &env);
                let ctl = ctl_for(&cfg, &e)?;
                return release::test_release(&ctl, &tag, !no_suites).await;
            }
            TestCmd::Differential {
                processes: _,
                ops,
                seed,
                no_up,
            } => {
                let started_here = !no_up && !dev::dev_json_path().exists();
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
                    })
                    .await?;
                }
                let d = dev::load_dev()?;
                let t = dev_target(&d, "d_diff")?;
                let suite =
                    testing::differential::run(&t, testing::differential::DiffOpts { ops, seed })
                        .await;
                let code = testing::summary(&[suite]);
                let _ = dev::dev_ctl(&d)
                    .rollout_log(
                        "ctl",
                        "test-differential",
                        Some(&format!(
                            "{ops} ops seed {seed}: {}",
                            if code == 0 { "ok" } else { "FAILED" }
                        )),
                    )
                    .await;
                if started_here {
                    dev::down(true).await?;
                }
                return Ok(code);
            }
            TestCmd::S3tests {
                processes: _,
                no_up,
            } => {
                let started_here = !no_up && !dev::dev_json_path().exists();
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
            } => {
                let suite = testing::warp::run(&duration, &mode).await;
                return Ok(testing::summary(&[suite]));
            }
            TestCmd::Overflow {
                processes: _,
                no_up,
            } => {
                let started_here = !no_up && !dev::dev_json_path().exists();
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
                let started_here = !no_up && !dev::dev_json_path().exists();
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
                    })
                    .await?;
                }
                let ctl = dev::dev_ctl(&dev::load_dev()?);
                let suite = testing::providers::run(&ctl).await;
                let code = testing::summary(&[suite]);
                if started_here {
                    dev::down(true).await?;
                }
                return Ok(code);
            }
            TestCmd::Client { iroh } => {
                let d = dev::load_dev().map_err(|_| {
                    anyhow::anyhow!(
                        "no running environment: `azctl dev up --processes` (or `--vms`) first"
                    )
                })?;
                let iso = build::iso_dir()?;
                let mut cmd = std::process::Command::new("cargo");
                cmd.current_dir(&iso)
                    .args(["test", "-p", "azlin-client"])
                    .env("AZLIN_TOKEN_URL", &d.token_url)
                    .env("CARGO_INCREMENTAL", "0");
                if iroh {
                    cmd.args(["--features", "iroh"]);
                    // the first node's iroh id is its Ed25519 identity (sign_pubkey), reported by /admin/status
                    let ops = ops::Ops::new(cfg.clone(), dev::DEV_ENV.into())?;
                    if let Some(n) = ops.ctl.nodes(None).await?.first() {
                        if let Ok(st) = ops.admin_get(n, "/admin/status").await {
                            let v: serde_json::Value =
                                serde_json::from_str(&st).unwrap_or_default();
                            if let Some(id) = v["iroh_id"].as_str() {
                                cmd.env("AZLIN_IROH_NODE", id);
                            }
                            // the bound UDP socket, so the test dials directly instead of through discovery
                            if let Some(a) = v["iroh_addrs"].as_array().and_then(|a| {
                                a.iter()
                                    .filter_map(|x| x.as_str())
                                    .find(|x| x.contains('.'))
                            }) {
                                let port = a.rsplit(':').next().unwrap_or("0");
                                cmd.env("AZLIN_IROH_ADDR", format!("127.0.0.1:{port}"));
                            }
                        }
                    }
                }
                cmd.args(["--", "--ignored", "--nocapture", "--test-threads", "2"]);
                let st = cmd.status()?;
                let code = if st.success() { 0 } else { 1 };
                record_suite("test-client", if iroh { "iroh" } else { "http" }, code).await;
                return Ok(code);
            }
            TestCmd::Cli { no_up } => {
                let started_here = !no_up && !dev::dev_json_path().exists();
                if started_here {
                    dev::up(dev::UpOpts {
                        processes: true,
                        nodes: 0,
                        layout: "2+1".into(),
                        no_token: false,
                        fast_raft: true,
                        disks_per_node: 1,
                        extra_node_args: vec![],
                        fault_proxy: false,
                        canary_release: None,
                        target: None,
                    })
                    .await?;
                }
                let view = testing::dev_helpers::DevView::load()?;
                let suite = testing::cli::run(&view).await;
                let code = testing::summary(&[suite]);
                record_suite("test-cli", "dev", code).await;
                if started_here {
                    dev::down(true).await?;
                }
                return Ok(code);
            }
            TestCmd::Kernel { target, keep } => {
                let all = ["cloud-x86", "sx65", "qemu-arm64"];
                let wanted: Vec<String> = if target.is_empty() || target.iter().any(|t| t == "all")
                {
                    all.iter()
                        .map(|t| t.to_string())
                        .filter(|t| {
                            target.iter().any(|x| x == "all")
                                || testing::kernel::Target::parse(t)
                                    .and_then(|t| t.kernel())
                                    .is_ok()
                        })
                        .collect()
                } else {
                    target
                };
                anyhow::ensure!(
                    !wanted.is_empty(),
                    "no kernel in iso/out/: `azctl build --kernels` or download the CI artifact"
                );
                let mut suites = Vec::new();
                for t in wanted {
                    suites.push(testing::kernel::boot_test(vm::Target::parse(&t)?, keep).await);
                }
                return Ok(testing::summary(&suites));
            }
            #[cfg(feature = "dev")]
            TestCmd::Sim {
                seeds,
                start_seed,
                ops,
                clients,
                layout,
                verbose,
            } => {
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
                println!(
                    "== sim: {} seeds from {}, {}+{}, {} clients x {} ops",
                    seeds, start_seed, k, m, clients, ops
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
            target,
        } => match cmd {
            Some(BuildCmd::Fetch { only, sync }) => build::fetch(only.as_deref(), sync).await?,
            Some(BuildCmd::CheckInputs {
                kernel,
                cves,
                all,
                json,
            }) => {
                return inputs::check(inputs::CheckOpts {
                    kernel,
                    cves,
                    all,
                    json,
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
                    targets: target,
                    release,
                })
                .await?
            }
        },
        Cmd::Revoke { drive, member } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            ctl.revoke(&drive, member.as_deref()).await?;
            println!(
                "revoked {drive}{}",
                member.map(|m| format!(" member {m}")).unwrap_or_default()
            );
        }
        Cmd::Secrets { cmd } => {
            let e = env_of(&cfg, &env);
            let mut cfg2 = cfg.clone();
            match cmd {
                SecretsCmd::Init { local } => secrets::init(&mut cfg2, local)?,
                SecretsCmd::Edit { file } => secrets::edit(&cfg, &file)?,
                SecretsCmd::Get { path } => println!("{}", secrets::get(&cfg, &path)?),
                SecretsCmd::Set { path, value } => {
                    secrets::set(&cfg, &path, &value)?;
                    println!("set {path}");
                }
                SecretsCmd::List => secrets::list(&cfg)?,
                SecretsCmd::Push { what, dry_run } => {
                    anyhow::ensure!(what == "token-server", "only `push token-server` exists");
                    live_guard(&e, yes)?;
                    secrets::push_token_server(&cfg, &e, dry_run)?;
                }
                SecretsCmd::Rotate { name } => {
                    live_guard(&e, yes)?;
                    secrets::rotate(&cfg, &e, &name, yes).await?;
                }
                SecretsCmd::AddRecipient { pubkey } => secrets::add_recipient(&cfg, &pubkey)?,
            }
        }
        Cmd::Hetzner { cmd } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            match cmd {
                HetznerCmd::Status { dry_run } => {
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    print!("{}", providers::status(&api, &ctl).await?);
                }
            }
        }
        Cmd::Lb { cmd } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            match cmd {
                LbCmd::Sync { dry_run } => {
                    live_guard(&e, yes)?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    let plan = providers::lb_sync(&api, &ctl, yes).await?;
                    for c in &plan.creates {
                        println!("created {c}");
                    }
                    for u in &plan.updates {
                        println!("updated {u}");
                    }
                    for d in &plan.deletes {
                        println!("deleted {d}");
                    }
                    if !dry_run {
                        ctl.rollout_log(
                            "ctl",
                            "lb-sync",
                            Some(&format!(
                                "{} creates, {} updates, {} deletes",
                                plan.creates.len(),
                                plan.updates.len(),
                                plan.deletes.len()
                            )),
                        )
                        .await?;
                    }
                    println!("in sync");
                }
            }
        }
        Cmd::Dns { cmd } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            match cmd {
                DnsCmd::Rdns { dry_run } => {
                    live_guard(&e, yes)?;
                    let api = providers::Api::new(cfg.clone(), e.clone(), dry_run);
                    let n = providers::rdns(&api, &ctl).await?;
                    println!("{n} PTR records set");
                }
            }
        }
        Cmd::Release { cmd } => {
            let e = env_of(&cfg, &env);
            match cmd {
                ReleaseCmd::Prepare { tag } => release::prepare(&tag, yes)?,
                ReleaseCmd::Sign { offline, dev } => {
                    let kid = release::sign(&cfg, &e, offline, dev)?;
                    println!("signed with key {kid}");
                }
                ReleaseCmd::Publish {
                    tag,
                    dry_run,
                    offline,
                } => {
                    live_guard(&e, yes)?;
                    let ctl = ctl_for(&cfg, &e)?;
                    release::publish(
                        &cfg,
                        &e,
                        &ctl,
                        release::PublishOpts {
                            tag,
                            dry_run,
                            offline,
                            dir: None,
                            allow_unverified: false,
                        },
                    )
                    .await?;
                }
                ReleaseCmd::Keygen => {
                    let mut seed = [0u8; 32];
                    azlin_proto::random_bytes(&mut seed);
                    let key = ed25519_dalek::SigningKey::from_bytes(&seed);
                    println!(
                        "public (AZLIN_RELEASE_PUBKEY, compiled into the image):\n  {}\nprivate (gh secret set AZLIN_RELEASE_KEY --env release; never commit it):\n  {}",
                        azlin_proto::b64(key.verifying_key().as_bytes()),
                        azlin_proto::b64(&key.to_bytes())
                    );
                }
            }
        }
        Cmd::Rollout { cmd } => {
            let e = env_of(&cfg, &env);
            live_guard(&e, yes)?;
            let ctl = ctl_for(&cfg, &e)?;
            match cmd {
                RolloutCmd::Start {
                    version,
                    block,
                    dry_run,
                    wait_secs,
                    soak_secs,
                    no_wait,
                } => {
                    release::rollout(
                        &ctl,
                        &version,
                        block.as_deref(),
                        dry_run,
                        yes,
                        (!no_wait).then_some((wait_secs, soak_secs)),
                    )
                    .await?
                }
                RolloutCmd::Halt { reason } => {
                    release::halt(&ctl, &reason).await?;
                    println!("rollouts halted: {reason}");
                }
                RolloutCmd::Resume => {
                    release::resume(&ctl).await?;
                    println!("rollouts resumed");
                }
                RolloutCmd::Status => print!("{}", release::status_text(&ctl).await?),
            }
        }
        Cmd::Rollback {
            version,
            block,
            dry_run,
        } => {
            let e = env_of(&cfg, &env);
            live_guard(&e, yes)?;
            let ctl = ctl_for(&cfg, &e)?;
            release::rollback(&ctl, &version, block.as_deref(), dry_run, yes).await?;
        }
        Cmd::Incident { cmd } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            match cmd {
                IncidentCmd::Drive { id } => print!("{}", incident::drive_text(&ctl, &id).await?),
            }
        }
        Cmd::Link { cmd } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            match cmd {
                LinkCmd::Block {
                    link_id,
                    reason,
                    report,
                } => {
                    live_guard(&e, yes)?;
                    if !config::confirm(
                        &format!("block public link {link_id} for every node?"),
                        yes,
                    )? {
                        return Ok(1);
                    }
                    incident::link_block(&ctl, &link_id, &reason, report).await?;
                    println!("link {link_id} blocked (nodes refuse it on their next poll)");
                }
                LinkCmd::Unblock { link_id } => {
                    live_guard(&e, yes)?;
                    let n = incident::link_unblock(&ctl, &link_id).await?;
                    println!("{n} block(s) on {link_id} lifted");
                }
                LinkCmd::List => print!("{}", incident::link_blocks_text(&ctl).await?),
            }
        }
        Cmd::Overflow { cmd } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            match cmd {
                OverflowCmd::Up {
                    name,
                    layout,
                    endpoint,
                    bucket,
                    access_key,
                    secret_key,
                    server_type,
                    location,
                    dry_run,
                } => {
                    live_guard(&e, yes)?;
                    overflow::up(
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
                            server_type,
                            location,
                            dry_run,
                            yes,
                        },
                    )
                    .await?;
                }
                OverflowCmd::Drill {
                    block,
                    objects,
                    size,
                } => {
                    let ok = overflow::drill(
                        &ctl,
                        overflow::DrillOpts {
                            block,
                            objects,
                            size,
                        },
                    )
                    .await?;
                    return Ok(if ok { 0 } else { 1 });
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
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            let o = verify::VerifyOpts {
                bucket,
                records,
                rate_bytes: control::parse_size(&rate)? as u64,
                limit,
            };
            loop {
                let rep = verify::run(&ctl, &o).await?;
                print!("{}", verify::text(&rep));
                let bad = !rep.wrong_bytes.is_empty()
                    || !rep.unreadable.is_empty()
                    || !rep.missing_from_bucket.is_empty();
                if !repeat {
                    return Ok(if bad { 1 } else { 0 });
                }
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            }
        }
        Cmd::Trial { cmd } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            match cmd {
                TrialCmd::Report => print!("{}", trial::report(&ctl).await?),
            }
        }
        Cmd::Voucher { cmd } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            match cmd {
                VoucherCmd::Issue {
                    tier,
                    months,
                    value,
                    count,
                    channel,
                    pdf,
                } => {
                    live_guard(&e, yes)?;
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
                    println!("{} voucher(s) issued (shown once):", r.codes.len());
                    for c in &r.codes {
                        println!("  {c}");
                    }
                    if let Some(p) = r.pdf {
                        println!("PDF: {p}");
                    }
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
            let e = if use_dev {
                dev::DEV_ENV.to_string()
            } else {
                env_of(&cfg, &env)
            };
            if use_dev {
                dev::dev_secret_env_public();
            }
            let seed = control::jwt_seed(&e)
                .ok_or_else(|| anyhow::anyhow!("no jwt-seed for env {e}: run `azctl init`"))?;
            if public_pem {
                print!("{}", control::jwt_public_pem(&seed));
                return Ok(0);
            }
            let secs = azlin_proto::time::parse_duration_secs(&expires)
                .ok_or_else(|| anyhow::anyhow!("bad duration"))?;
            println!(
                "{}",
                control::mint_jwt(&seed, &access, azinit::util::now() + secs, sub.as_deref())
            );
        }
        Cmd::Status { block } => {
            let ops = ops::Ops::new(cfg.clone(), env_of(&cfg, &env))?;
            print!("{}", ops.status_text(block.as_deref()).await?);
        }
        Cmd::Logs {
            follow,
            node,
            level,
            since,
            raw,
        } => {
            let ops = ops::Ops::new(cfg.clone(), env_of(&cfg, &env))?;
            ops.logs(follow, node.as_deref(), level.as_deref(), &since, raw)
                .await?;
        }
        Cmd::Report { discord } => {
            let ops = ops::Ops::new(cfg.clone(), env_of(&cfg, &env))?;
            print!("{}", ops.report(discord).await?);
        }
        Cmd::Disks => {
            let ops = ops::Ops::new(cfg.clone(), env_of(&cfg, &env))?;
            print!("{}", ops.disks_text().await?);
        }
        Cmd::Site { cmd } => {
            let e = env_of(&cfg, &env);
            let ops = ops::Ops::new(cfg.clone(), e.clone())?;
            match cmd {
                SiteCmd::Create {
                    name,
                    provider,
                    location,
                    target,
                    weight,
                    notes,
                } => {
                    let s = sites::create(
                        &ops.ctl,
                        &name,
                        &provider,
                        location.as_deref(),
                        &target,
                        weight,
                        notes.as_deref(),
                    )
                    .await?;
                    println!(
                        "site {} ({}, {}) image {} weight {}",
                        s.name,
                        s.provider,
                        s.location.unwrap_or_else(|| "-".into()),
                        s.target,
                        s.weight
                    );
                }
                SiteCmd::List => {
                    let all = sites::sites(&ops.ctl).await?;
                    if all.is_empty() {
                        println!("no sites");
                    }
                    for s in all {
                        println!(
                            "{:<14} {:<13} {:<8} image {:<10} weight {:>4}  {}",
                            s.name,
                            s.provider,
                            s.location.unwrap_or_else(|| "-".into()),
                            s.target,
                            s.weight,
                            if s.draining { "DRAINING" } else { "placing" }
                        );
                    }
                }
                SiteCmd::Status => print!("{}", sites::status_text(&ops).await?),
                SiteCmd::Set {
                    name,
                    weight,
                    target,
                    provider,
                    location,
                    notes,
                } => {
                    let s = sites::set(
                        &ops.ctl,
                        &name,
                        weight,
                        target.as_deref(),
                        provider.as_deref(),
                        location.as_deref(),
                        notes.as_deref(),
                    )
                    .await?;
                    println!("site {} image {} weight {}", s.name, s.target, s.weight);
                }
                SiteCmd::Prefer {
                    name,
                    weight,
                    others,
                } => {
                    live_guard(&e, yes)?;
                    for s in sites::prefer(&ops.ctl, &name, weight, others).await? {
                        println!(
                            "{:<14} weight {:>4}{}",
                            s.name,
                            s.weight,
                            if s.name == name { "  <- preferred" } else { "" }
                        );
                    }
                }
                SiteCmd::Drain {
                    name,
                    do_move,
                    finish,
                } => {
                    live_guard(&e, yes)?;
                    sites::drain(&ops, &name, do_move, finish, yes).await?;
                }
                SiteCmd::Undrain { name } => {
                    sites::set_draining(&ops.ctl, &name, false).await?;
                    println!("site {name} takes new buckets again");
                }
            }
        }
        Cmd::Disk { cmd } => {
            let e = env_of(&cfg, &env);
            let ops = ops::Ops::new(cfg.clone(), e.clone())?;
            match cmd {
                DiskCmd::Status { node } => {
                    print!("{}", sites::disk_status_text(&ops, &node).await?)
                }
                DiskCmd::Evacuate { node, disk } => {
                    live_guard(&e, yes)?;
                    sites::disk_evacuate(&ops, &node, &disk, yes).await?;
                }
                DiskCmd::Rebalance { node } => sites::disk_rebalance(&ops, &node).await?,
                DiskCmd::Rescan { node } => {
                    sites::disk_rescan(&ops, &node).await?;
                }
            }
        }
        Cmd::Repair { block } => {
            let ops = ops::Ops::new(cfg.clone(), env_of(&cfg, &env))?;
            print!("{}", ops.repair_text(&block).await?);
        }
        Cmd::Capacity => {
            let ops = ops::Ops::new(cfg.clone(), env_of(&cfg, &env))?;
            print!("{}", ops.capacity_text().await?);
        }
        Cmd::Reports { cmd } => {
            let ops = ops::Ops::new(cfg.clone(), env_of(&cfg, &env))?;
            match cmd {
                None => print!("{}", ops.reports_text(false).await?),
                Some(ReportsCmd::All) => print!("{}", ops.reports_text(true).await?),
                Some(ReportsCmd::Decide {
                    id,
                    decision,
                    block,
                }) => {
                    if block && !config::confirm(&format!("block the link of report #{id}?"), yes)?
                    {
                        return Ok(1);
                    }
                    ops.report_decide(id, &decision, block).await?;
                    println!("report #{id} decided");
                }
            }
        }
        Cmd::Trace { request_id } => {
            let ops = ops::Ops::new(cfg.clone(), env_of(&cfg, &env))?;
            print!("{}", ops.trace_text(&request_id).await?);
        }
        Cmd::Watch { dry_run, interval } => {
            let ops = ops::Ops::new(cfg.clone(), env_of(&cfg, &env))?;
            loop {
                let o = ops.watch_once(dry_run).await?;
                println!(
                    "{}: {} open page(s), {} opened, {} cleared; status {}",
                    azlin_proto::time::rfc3339(azinit::util::now()),
                    o.open.len() + o.opened.len(),
                    o.opened.len(),
                    o.resolved.len(),
                    o.status["status"]
                );
                let Some(secs) = interval else { break };
                tokio::time::sleep(std::time::Duration::from_secs(secs.max(5))).await;
            }
        }
        Cmd::NodeConfig { key, value } => {
            let e = env_of(&cfg, &env);
            let ctl = ctl_for(&cfg, &e)?;
            ctl.node_config_set(&key, &value).await?;
            println!("node_config {key} = {value}");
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
    let started_here = !no_up && !dev::dev_json_path().exists();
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
        })
        .await?;
    }
    let d = dev::load_dev()?;
    let t = dev_target(&d, "d_e2e")?;
    let want = |name: &str| only.is_empty() || only.iter().any(|o| o == name);
    let mut suites = Vec::new();
    println!("== e2e against {} ({} nodes)", t.endpoint, t.nodes.len());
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
        if let Some(u) = &t.token_url {
            suites.push(testing::e2e::token_flow(&t, u).await);
        }
    }
    if want("aws") {
        suites.push(testing::e2e::aws_cli(&t).await);
    }
    if want("rclone") {
        suites.push(testing::e2e::rclone(&t).await);
    }
    let code = testing::summary(&suites);
    if started_here && !keep {
        dev::down(true).await?;
    }
    Ok(code)
}

/// A test target for the running dev environment, with rw credentials under `drive`.
fn dev_target(d: &dev::DevJson, drive: &str) -> anyhow::Result<testing::Target> {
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

struct ChaosOpts {
    processes: bool,
    scenario: Option<String>,
    random: bool,
    minutes: u64,
    seed: u64,
    quick: bool,
    layout: String,
    fault_proxy: bool,
    no_up: bool,
    keep: bool,
}

async fn test_chaos(o: ChaosOpts) -> anyhow::Result<i32> {
    use testing::chaos;
    let started_here = !o.no_up && !dev::dev_json_path().exists();
    if started_here {
        dev::up(dev::UpOpts {
            processes: o.processes,
            nodes: 0,
            layout: o.layout.clone(),
            no_token: false,
            fast_raft: true,
            disks_per_node: 2,
            extra_node_args: vec![],
            fault_proxy: o.fault_proxy,
            canary_release: None,
            target: None,
        })
        .await?;
    }
    let d = dev::load_dev()?;
    let target = dev_target(&d, "d_chaos")?;
    let view = testing::dev_helpers::DevView::load()?;
    let res = std::sync::Arc::new(testing::invariants::Resources::default());
    let sampler = res.spawn_sampler(view.clone());
    let proxy = testing::dev_helpers::Proxy::from_dev(&view);
    let with_proxy = proxy.is_some();
    let cx = chaos::Ctx {
        dev: view,
        target,
        res,
        quick: o.quick,
        proxy,
    };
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
    println!(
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
    let mut suites = Vec::new();
    for name in names {
        suites.push(chaos::run_scenario(&cx, name).await);
    }
    sampler.abort();
    let code = testing::summary(&suites);
    if started_here && !o.keep {
        dev::down(true).await?;
    }
    Ok(code)
}
