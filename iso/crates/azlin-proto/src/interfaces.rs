//! The interfaces between the node's programs and the people who run it (RF28, class K26): init,
//! s3d, logship, azctl, the rescue script and the kernel configuration agree on ports, schemes,
//! file names, labels, request words and exit codes by spelling. The server half of one of them
//! became TLS-only and the hand-written client half in init did not (REVIEW28 B7-1), and no test
//! started the real server and ran the real client.
//!
//! [`INTERFACES`] lists each one with its two halves and the PAIR TEST that drives the real server
//! and the real client against each other (and says in a comment which change to either half it
//! was seen to fail on). The tests of this crate keep the list from going stale:
//! - `every_interface_names_a_test_that_exists`: each pair test is a function of the repository
//!   (those not written yet are counted in [`PAIR_TESTS_TODO`], which only shrinks);
//! - `every_run_azlin_path_belongs_to_an_interface`: every `/run/azlin/...` path a program of the
//!   node names is one an interface owns;
//! - `contract_every_outbound_primitive_in_init_is_declared`: every network client and every
//!   child process of init is counted against the interface it serves.
//!
//! B30-N-INIT builds the `azinit/src/contract/` modules (the spellings, the typed requests, the
//! exit classes) and the pair tests, and shortens [`PAIR_TESTS_TODO`] as it does; this is the
//! registry it works against. A new interface is a row here in the commit that adds it.

/// One interface: its halves and the test that drives both.
#[derive(Debug, Clone, Copy)]
pub struct Interface {
    /// A short stable name.
    pub name: &'static str,
    /// Who answers or writes, as `file: item` (from `iso/crates/`).
    pub server: &'static str,
    /// Who asks or reads.
    pub client: &'static str,
    /// The `/run/azlin` paths the interface owns (a prefix owns everything under it).
    pub paths: &'static [&'static str],
    /// The function that drives the real server and the real client against each other.
    pub pair_test: &'static str,
}

const fn i(
    name: &'static str,
    server: &'static str,
    client: &'static str,
    paths: &'static [&'static str],
    pair_test: &'static str,
) -> Interface {
    Interface {
        name,
        server,
        client,
        paths,
        pair_test,
    }
}

/// Every interface of the node. The first nine are AR4-1's; the others are the clients init makes
/// of servers that are not ours and the files it shares with its children.
pub const INTERFACES: &[Interface] = &[
    i(
        "admin-health",
        "azinit/src/s3d/status.rs: the admin port (TLS)",
        "azinit/src/init/health.rs and liveness.rs: the probe",
        &[],
        "http_status_reaches_the_real_admin_tls_server",
    ),
    i(
        "init-requests",
        "azinit/src/init/disks.rs: handle_requests_in",
        "azinit/src/s3d/disks.rs: send_to_init (an InitRequest)",
        &["/run/azlin/disks"],
        "init_requests_pair",
    ),
    i(
        "next-dir",
        "azinit/src/s3d/upgrade.rs: the staged release and `ready`",
        "azinit/src/init/upgrade.rs: the check and the kexec",
        &["/run/azlin/next"],
        "next_dir_pair",
    ),
    i(
        "health-dir",
        "azinit/src/init/smartd.rs: the disk readings",
        "azinit/src/s3d/health.rs: to_smart",
        &["/run/azlin/health"],
        "health_dir_pair",
    ),
    i(
        "config-dir",
        "azinit/src/init/config.rs: answer_requests",
        "azinit/src/s3d/admin.rs: persist",
        &["/run/azlin/config"],
        "config_dir_pair",
    ),
    i(
        "firewall-peers",
        "azinit/src/init/firewall.rs: the peer set it applies",
        "azinit/src/s3d/netops.rs: PEERS_FILE",
        &["/run/azlin/firewall", "/run/azlin/netx.json"],
        "firewall_peers_pair",
    ),
    i(
        "exit",
        "azinit/src/main.rs: how s3d ends",
        "azinit/src/init/supervisor.rs: CrashWindow",
        &[],
        "exit_classes_pair",
    ),
    i(
        "labels",
        "azlin-proto/src/node_toml.rs: the label rule",
        "azinit/src/init/disks.rs, s3d/health.rs and iso/image/provision-rescue.sh",
        &[],
        "labels_pair",
    ),
    i(
        "rescue-env",
        "azctl/src/ctl/fleet.rs: script_env, the environment of the rescue script",
        "iso/image/provision-rescue.sh: the variables it reads",
        &[],
        "rescue_env_pair",
    ),
    i(
        "admin-from",
        "azlin-proto/src/netops.rs: the one admin_from rule",
        "azinit/src/init/firewall.rs, s3d/netops.rs and azctl/src/ctl/firewall.rs",
        &[],
        "admin_from_pair",
    ),
    i(
        "node-toml",
        "azinit/src/init/mod.rs: the node.toml init writes for its children",
        "azinit/src/s3d/mod.rs and init/logship.rs: the readers",
        &["/run/azlin/node.toml", "/run/azlin/home"],
        "node_toml_pair",
    ),
    i(
        "log-ring",
        "azinit/src/init/ring.rs and log.rs: the ring",
        "azinit/src/init/logship.rs: what it ships",
        &["/run/azlin/log", "/run/azlin/logship"],
        "log_ring_pair",
    ),
    i(
        "cloud-metadata",
        "a cloud's metadata service (link-local, plain HTTP)",
        "azinit/src/init/config.rs: fetch_metadata",
        &[],
        "the_metadata_answer_is_its_body",
    ),
    i(
        "dhcp",
        "the network's DHCP server",
        "azinit/src/init/net.rs: the client on port 68",
        &[],
        "dhcp_pair",
    ),
    i(
        "sntp",
        "an NTP server",
        "azinit/src/init/sntp.rs: the client",
        &[],
        "every_address_of_a_server_is_asked_until_one_answers",
    ),
    i(
        "mkfs",
        "the image's static mkfs.xfs",
        "azinit/src/init/format.rs: Formats",
        &[],
        "mkfs_pair",
    ),
    i(
        "children",
        "azinit/src/init/supervisor.rs: s3d and logship as children",
        "azinit/src/s3d and init/logship.rs: the processes",
        &[],
        "children_pair",
    ),
];

/// The pair tests that are not written yet, each with the lane that writes it. It only shrinks:
/// a pair test that exists but is still listed here fails `every_interface_names_a_test_that_exists`.
pub const PAIR_TESTS_TODO: &[(&str, &str)] = &[
    ("next-dir", "B30-N-INIT"),
    ("config-dir", "B30-N-INIT"),
    ("firewall-peers", "B30-N-INIT"),
    ("node-toml", "B30-N-INIT"),
    ("log-ring", "B30-N-INIT"),
    ("dhcp", "B30-N-INIT"),
    ("mkfs", "B30-N-INIT"),
    ("children", "B30-N-INIT"),
];

/// The interface that owns `path` (a `/run/azlin/...` path a program names), if any.
#[must_use]
pub fn owner_of(path: &str) -> Option<&'static Interface> {
    INTERFACES.iter().find(|i| {
        i.paths.iter().any(|p| {
            path == *p
                || path
                    .strip_prefix(p)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    })
}

#[cfg(test)]
#[path = "tests/interfaces_tests.rs"]
mod tests;
