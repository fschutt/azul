//! The mesh of a person's own machines over iroh: a laptop gives a job to a stronger machine on the same network, with
//! nothing to configure. One program (`azci`), a few words (`azci mesh serve`, `azci join`, `azci node accept`,
//! `azci run --node NAME -- '<cmd>'`), the log comes back while the job runs.
//!
//! How machines come together: the first machine that runs `azci mesh serve` founds a mesh and holds its owner key. A new
//! machine runs `azci join`; it finds a serving machine on the local network and asks. It prints a code of six digits and
//! its fingerprint, the serving machine prints "machine xyz wants to join" with the same two, and a person compares the
//! screens before accepting. Nothing is accepted by itself, a request expires, only the founder signs the list of members.
//!
//! What crosses the mesh: signed jobs (the files of a job by hash, the log, the files the job wrote) and lists of members.
//! A secret crosses it only when the person names it for a job (`--secret NAME`), and then sealed to a key that the machine makes
//! for that one job (`seal.rs`, post-quantum and classical together). Nothing else of a keyring crosses it.
//!
//! Cryptography, stated plainly (ledger row M-PQ): the connections are iroh's, QUIC with TLS 1.3 and the ed25519 id of each
//! machine. That key exchange and that identity are CLASSICAL (ed25519, X25519), not post-quantum, and they sit outside
//! azlin-crypto's roles. What the machines sign themselves goes through azlin-crypto at suite 3, the hardest one (a
//! classical and a post-quantum signature, both must verify): the jobs, the list of members, the requests to join. The
//! files and the log travel inside the iroh connection and have only its protection, so a person who records the traffic
//! today could read it with a quantum computer later. That is fine between a person's own machines for jobs and tools, and
//! it is the reason the secrets of a job are sealed by themselves; the fix for the rest (a suite-3 handshake of azlin-crypto inside
//! the stream, or iroh's own hybrid group once it has one) is due before the mesh carries more.
//!
//! Privacy: no public relay and no DNS or pkarr lookup (those hand ids and connection times to a third party). The machines
//! find each other by mDNS on the local network. A relay is used only when the person names one (`azci mesh set relay`).
//! No port is open and no endpoint is made until a mesh command asks for it; nothing runs at program start.
//!
//! Modules: `keys` (the key of a machine, the owner key), `devices` (the signed list of members), `rights` (what each machine may do, signed by the owner), `pair` (the join protocol),
//! `signed` (a signed job, and a signed message about one), `remote` (the machine that sent a job follows it), `endpoint` (the iroh endpoint), `wire` (frames), `blobs` (files by hash), `seal` (the secrets of a job),
//! `ci_net` (the members a workflow run spreads over), `exec` (the runner
//! behind a seam), `serve` (the serving machine), `client` (this machine's side), `cli` (the words), `limits` (every cap).

pub mod blobs;
pub mod ci_net;
pub mod cli;
pub mod client;
pub mod custody;
pub mod devices;
pub mod endpoint;
pub mod exec;
pub mod keys;
pub mod leave;
pub mod limits;
pub mod names;
pub mod network;
pub mod pair;
pub mod release;
pub mod remote;
pub mod rights;
pub mod rights_net;
pub mod seal;
pub mod serve;
pub mod signed;
pub mod stats_net;
pub mod util;
pub mod wire;

/// A fresh folder for a test, below the workspace's target folder.
#[cfg(test)]
pub(crate) fn scratch(name: &str) -> crate::scratch::Scratch {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-mesh-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    crate::scratch::Scratch::new(path)
}

#[cfg(test)]
#[path = "net/loopback_test.rs"]
mod loopback_tests;
