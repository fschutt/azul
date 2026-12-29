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
//! Cryptography, stated plainly (ledger row M-PQ): the connections are iroh's, QUIC with TLS 1.3 and a hybrid key exchange (a classical and a
//! post-quantum group together); a machine that offers only a classical one gets no connection. iroh knows a machine by an ed25519 key, which is
//! classical and says only where it is dialed. Who a machine is, both ends prove inside each stream with their keys of suite 3 (a classical and a
//! post-quantum signature, both must verify) over the exporter of that connection: `azlin-mesh` does it, for every program of ours. The jobs, the list of
//! members, the settings and the requests to join are signed with the same suite.
//!
//! Privacy: no public relay and no DNS or pkarr lookup (those hand ids and connection times to a third party). The machines
//! find each other by mDNS on the local network. A relay is used only when the person names one (`azci mesh set relay`).
//! No port is open and no endpoint is made until a mesh command asks for it; nothing runs at program start.
//!
//! The list of members, the proof, the records of a stream and the transfer of files are those of the crate `azlin-mesh`.
//!
//! Modules: `keys` (the key of a machine, the owner key), `members` (the list of members as azci reads it), `rights` (what each machine may do, signed by the owner), `pair` (the join protocol),
//! `signed` (a signed job, and a signed message about one), `remote` (the machine that sent a job follows it), `endpoint` (the iroh endpoint), `link` (a proven link to a member), `talk` (what is said on it),
//! `stranger` (what a machine that is no member may say), `relay` (whether the relay is reachable), `blobs` (the files of a job by hash), `seal` (the secrets of a job),
//! `ci_net` (the members a workflow run spreads over), `exec` (the runner
//! behind a seam), `serve` (the serving machine), `client` (this machine's side), `cli` (the words), `limits` (every cap).

pub mod alert_net;
pub mod approved;
pub mod blobs;
pub mod ci_net;
pub mod cli;
pub mod client;
pub mod custody;
pub mod endpoint;
pub mod exec;
pub mod keys;
pub mod leave;
pub mod limits;
pub mod link;
pub mod members;
pub mod names;
pub mod network;
pub mod over_ssh;
pub mod pair;
pub mod parts;
pub mod relay;
pub mod release;
pub mod remote;
pub mod rights;
pub mod rights_net;
pub mod seal;
pub mod serve;
pub mod signed;
pub mod stats_net;
pub mod stranger;
pub mod talk;
pub mod util;

/// A fresh folder for a test, below the workspace's target folder.
#[cfg(test)]
pub(crate) fn scratch(name: &str) -> crate::scratch::Scratch {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-mesh-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    crate::scratch::Scratch::new(path)
}

/// A folder for the home of a machine that is asked for approvals. It lies outside of this checkout: azci reads no approval from a home in one.
#[cfg(test)]
pub(crate) fn scratch_home(name: &str) -> crate::scratch::Scratch {
    let path = std::env::temp_dir().join(format!("azci-mesh-home-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    crate::scratch::Scratch::new(path)
}

#[cfg(test)]
#[path = "net/loopback_test.rs"]
mod loopback_tests;
