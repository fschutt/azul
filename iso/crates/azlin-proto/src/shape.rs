//! The shape a node runs in (RF29, class K26): every result of the harness is obtained under a set
//! of overrides of production, and until now that set was in nobody's record. The firewall, the
//! production Raft timing, the TLS admin probe and the liveness cycle were never run in
//! production shape because the dev stack changes them all without saying so (REVIEW28 B7-8:
//! the node firewall's batch had never met a kernel).
//!
//! [`OVERRIDES`] is the table: each knob that makes a node differ from production, where it is
//! set, what production has instead, and why it exists. [`active`] says which of them a node has
//! set. A node reports their ids in `/admin/status` (`shape`, B30-N-STATUS), the harness prints
//! them first in every suite, and a scenario that cannot hold under an override says so
//! (`Needs`, B30-ORACLES-B) instead of passing in a shape it does not describe.
//!
//! The tests keep the table honest from both sides: every `[dev]` field is a row
//! (`every_dev_field_is_registered`), and every `cfg(feature = "dev")` site of the node and of
//! azctl is accounted for (`every_cfg_dev_site_is_accounted`, a counted ratchet).

use crate::node_toml::{Dev, NodeToml};

/// What an override changes about the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dim {
    /// How fast things happen: intervals, timeouts, retention, drain, Raft's elections.
    Timing,
    /// How bytes reach the node: TLS, plain ports, bind addresses, iroh's relay and lookup.
    Transport,
    /// What stands between the node and the wire or a stolen key: the firewall, key lifetimes,
    /// extra trusted keys.
    Security,
    /// What the node believes the time is.
    Clock,
    /// Disks and volumes: virtual disks, directories for disks, volume rotation, a disk's size.
    Storage,
    /// Who the node is among the others: its release, its relays, the control-plane engine.
    Topology,
}

/// Where an override is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A field of node.toml's `[dev]` section (the key).
    Dev(&'static str),
    /// A key of node.toml outside `[dev]` (its dotted path).
    Toml(&'static str),
    /// A command-line flag of s3d.
    Arg(&'static str),
    /// An environment variable of the s3d process.
    Env(&'static str),
    /// The stack itself, not the node (what the dev stack runs); no node can say it is set.
    Stack(&'static str),
}

/// One knob that makes a node differ from production.
#[derive(Debug, Clone, Copy)]
pub struct Override {
    /// A short stable name: what `/admin/status` reports and a scenario's `needs` names.
    pub id: &'static str,
    pub dim: Dim,
    pub source: Source,
    /// What a production node has.
    pub production: &'static str,
    /// Why the override exists (the test that needs it).
    pub why: &'static str,
}

const fn o(
    id: &'static str,
    dim: Dim,
    source: Source,
    production: &'static str,
    why: &'static str,
) -> Override {
    Override {
        id,
        dim,
        source,
        production,
        why,
    }
}

/// Every knob that makes a node differ from production. A new `[dev]` field, flag, variable or
/// node.toml key that tests set and production does not is a row here in the commit that adds it.
pub const OVERRIDES: &[Override] = &[
    // ---- node.toml [dev] ----
    o("dev-release-override", Dim::Topology, Source::Dev("release_override"), "the binary's own version", "canary routing tests report another release (D53)"),
    o("dev-clock-offset", Dim::Clock, Source::Dev("clock_offset_secs"), "0", "the clock-skew scenarios move the node's clock"),
    o("dev-poll-interval", Dim::Timing, Source::Dev("poll_interval_secs"), "30 s", "the dev stack polls the control database every 2 s so a test does not wait half a minute"),
    o("dev-cache-max-age", Dim::Timing, Source::Dev("cache_max_age_secs"), "24 h", "the stale-control-cache scenarios shorten the age after which writes are refused"),
    o("dev-repair-rate", Dim::Timing, Source::Dev("repair_rate_bytes"), "50 MB/s", "repair scenarios slow or speed the rebuild to see it in flight"),
    o("dev-delete-flag", Dim::Timing, Source::Dev("delete_flag_secs"), "the retention days", "retention scenarios shorten flagged -> cold"),
    o("dev-delete-purge", Dim::Timing, Source::Dev("delete_purge_secs"), "the retention days", "retention scenarios shorten cold -> purge"),
    o("dev-release-pubkeys", Dim::Security, Source::Dev("release_pubkeys"), "none", "the dev environment's release key, trusted besides the compiled-in ones"),
    o("dev-upgrade-poll", Dim::Timing, Source::Dev("upgrade_poll_secs"), "60 s", "upgrade scenarios look at desired_release every 3 s"),
    o("dev-drain", Dim::Timing, Source::Dev("drain_secs"), "60 s", "upgrade scenarios drain for 2 s (health interval + DNS TTL in production)"),
    o("dev-generation-overlap", Dim::Security, Source::Dev("generation_overlap_secs"), "13 h", "the master-rotation scenarios shorten the overlap (a release build never goes below 13 h)"),
    o("dev-dns-min-ttl", Dim::Timing, Source::Dev("dns_min_ttl_secs"), "300 s", "the dns-outage scenario shortens the DNS cache so its outage reaches the resolvers"),
    o("dev-virtual-disks", Dim::Storage, Source::Dev("virtual_disks"), "off", "the data disks are a hypervisor's virtual disks: no SMART, no vendor model"),
    o("dev-admin-token-lifetime", Dim::Security, Source::Dev("admin_token_lifetime_secs"), "the admin token's lifetime", "the expired-token scenario shortens it (a dev build only, never below the minimum)"),
    o("dev-read-slots", Dim::Transport, Source::Dev("read_slots"), "the write slots (8 to 256)", "R24 lowers the GET slots to fill the bound with a few stalled readers"),
    o("dev-start-step-budget", Dim::Timing, Source::Dev("start_step_budget_secs"), "20 min per step of the start", "the slowstart drill shortens the budget to see a step that hangs end the process with exit 70"),
    o("dev-start-delay", Dim::Timing, Source::Dev("start_delay_secs"), "none", "the slowstart drill pauses the start after the snapshots check, longer than init's old liveness grace"),
    o("dev-disk-total", Dim::Storage, Source::Dev("disk_total_bytes"), "each disk's own size", "the dev stack gives a process-mode disk a size: a directory has none"),
    // ---- node.toml outside [dev] ----
    o("ntp-off", Dim::Clock, Source::Toml("ntp"), "the public pool and the anycast fallbacks", "a local VM keeps its host's clock (`[\"off\"]`; a release build ignores it and says so)"),
    o("bind", Dim::Transport, Source::Toml("bind"), "0.0.0.0 in the image", "process mode binds the loopback"),
    o("data-dirs", Dim::Storage, Source::Toml("data_dirs"), "none: the labelled data disks", "process mode: directories stand in for the data disks"),
    o("iroh-port-0", Dim::Transport, Source::Toml("iroh.port"), "7001", "a random UDP port so several local nodes share one machine"),
    o("iroh-lookup-none", Dim::Transport, Source::Toml("iroh.address_lookup"), "n0", "the local stack keeps its nodes out of n0's DNS and names its own relay"),
    o("firewall-off", Dim::Security, Source::Toml("firewall.enabled"), "on (a release build keeps it on)", "the local stack and the process-mode suites have no netfilter"),
    o("tls-off", Dim::Transport, Source::Toml("tls.enabled"), "on: S3 over TLS with the block's certificate", "the local stack serves plain HTTP on the S3 port"),
    o("acme-mock-root", Dim::Security, Source::Toml("tls.extra_roots"), "none: only the public roots and the compiled-in ones", "the local stack trusts its mock ACME CA's root, so a node checks its own certificate against it"),
    // ---- s3d's command line and environment ----
    o("arg-fast-raft", Dim::Timing, Source::Arg("--fast-raft"), "the production election timeouts", "short Raft election timeouts so a failover test finishes in seconds (a release binary drops the flag)"),
    o("arg-max-volume-bytes", Dim::Storage, Source::Arg("--max-volume-bytes"), "the production volume size", "small volumes so rotation is reached by a test's few objects (a release binary drops the flag)"),
    o("env-release-override", Dim::Topology, Source::Env("AZLIN_RELEASE_OVERRIDE"), "unset", "the node re-executes itself with the version it was told to run (dev up, upgrade scenarios)"),
    // ---- the stack, not the node ----
    o("intervals-dev", Dim::Timing, Source::Stack("azinit s3d::Intervals: the dev numbers"), "the production loop intervals", "a dev build looks at liveness, upgrades and maintenance in seconds, not minutes"),
    o("control-plane-engine", Dim::Topology, Source::Stack("sqld in the dev stack, Turso in production"), "Turso", "the local stack runs the control database in sqld: per-verb grants and Turso's limits are not exercised"),
];

/// What a probe of the node can see: its node.toml, the flags s3d was started with, and the
/// environment (a function, so the module has no process state and tests pass their own).
pub struct Probe<'a> {
    pub node: &'a NodeToml,
    pub args: &'a [String],
    pub env: &'a dyn Fn(&str) -> Option<String>,
}

/// Whether node.toml's `[dev]` field `key` is not at its default.
fn dev_key_set(dev: &Dev, key: &str) -> bool {
    let value = |d: &Dev| {
        serde_json::to_value(d)
            .ok()
            .and_then(|v| v.get(key).cloned())
    };
    let (now, default) = (value(dev), value(&Dev::default()));
    // a field the type does not serialise cannot be said to be set
    now.is_some() && now != default
}

/// Whether the node.toml key at `path` differs from what production has (`node`: none asks only
/// whether the path is one this module probes). Every path that [`OVERRIDES`] names as a
/// `Source::Toml` is handled here; an unknown one is `None`, and `every_toml_override_is_probed`
/// fails.
fn toml_key_set(node: Option<&NodeToml>, path: &str) -> Option<bool> {
    let set = |f: &dyn Fn(&NodeToml) -> bool| node.is_some_and(f);
    Some(match path {
        "ntp" => set(&|n| n.ntp.iter().any(|s| s.trim().eq_ignore_ascii_case("off"))),
        "bind" => set(&|n| n.bind.is_some()),
        "data_dirs" => set(&|n| !n.data_dirs.is_empty()),
        "iroh.port" => set(&|n| n.iroh.port == Some(0)),
        "iroh.address_lookup" => set(&|n| !n.iroh.n0_lookup()),
        "firewall.enabled" => set(&|n| !n.firewall.enabled),
        "tls.enabled" => set(&|n| !n.tls.enabled),
        "tls.extra_roots" => set(&|n| !n.tls.extra_roots.is_empty()),
        _ => return None,
    })
}

/// Whether the node.toml path of a `Source::Toml` row is one [`active`] can probe.
#[must_use]
pub fn toml_path_is_probed(path: &str) -> bool {
    toml_key_set(None, path).is_some()
}

/// The overrides a node has set, against production's defaults, in the table's order.
#[must_use]
pub fn active(p: &Probe<'_>) -> Vec<&'static Override> {
    OVERRIDES
        .iter()
        .filter(|row| match row.source {
            Source::Dev(key) => dev_key_set(&p.node.dev, key),
            Source::Toml(path) => toml_key_set(Some(p.node), path).unwrap_or(false),
            Source::Arg(flag) => p.args.iter().any(|a| a == flag),
            Source::Env(name) => (p.env)(name).is_some(),
            Source::Stack(_) => false,
        })
        .collect()
}

#[cfg(test)]
#[path = "tests/shape_tests.rs"]
mod tests;
