//! azrun, the app runner of azproxy.
//!
//! The proxy serves files and runs no code. A site of the kind `wasix` is an app (PHP, WordPress, a Node or Python server) that this
//! program starts under Wasmer (WASIX) on a loopback port of its own, keeps healthy, and passes the requests of the proxy to.
//! One azrun process runs the apps of every site of one proxy. It speaks HTTP/1.1 on a unix socket; a request that carries
//! `X-Azrun-Site` is a request of a visitor, every other request is a call of the proxy to the runner (the paths under `/v1/`). Both say in
//! `X-Azrun-Network` which network of the server they mean: each has its own sites, files and secrets ([`networks`]).
//!
//! The pieces, from the bottom: `sys` (the signals and the split of a process; the only unsafe code but one call in `functions::inside`), `ports` (the loopback ports of the instances), `gate`
//! (one request, job or backup at a time on a database file), `logs` (the ring and the files of a site), `limits` (the caps of the
//! runner itself), `http` (the small HTTP/1.1 reader and writer), `plan` (what sdt.toml and the proxy's announcement say, as the
//! values one instance needs), `engine` (the command line of the engine), `child` (a process in its own group, its log and its
//! memory), `host_panic` (a panic of the engine itself, told from the guest's output by the tag of the run), `mounts` (the folders of a site), `phpwire` (the start file and the settings of a PHP app), `phprouter` (the router before the one of a PHP app), `quota`, `instance` (the supervisor of one app: start, health, restart, drain), `fault` (a panic costs the work for one visitor or one site and not the runner),
//! `workers` (more processes of an app for requests at the same moment), `room` (the memory for them), `jobs` (wp-cron, backups), `setup` (the step that sets a new site up before its first visitor), `functions` (server functions: a sandbox for each call), `forward` (one visitor's request to the app, with the limits), `runner` (the sites and their
//! instances), `networks` (one runner of sites for each network that the server was in), `bring` (the uploads of a site, taken over from an earlier network), `api` (the calls of the proxy), `server` (the unix socket), `client` (a call over the socket), `bridge` (what the proxy does with the runner: the tree of a version, the calls, one visitor's request) and `cli` (the program).
//! Without the feature `runner` there are only `words`, `network`, `http` and `unit`: what the owner's side of azproxy reads and writes, on every system.
//!
//! The crate holds no global state: every table is a field of the value that owns it.

#![deny(unsafe_code)]

#[cfg(all(feature = "runner", not(unix)))]
compile_error!("the app runner (feature `runner`) starts programs of a server with Linux: take this crate with `default-features = false` for another system");

pub mod address;
#[cfg(feature = "runner")]
pub mod ahead;
#[cfg(feature = "runner")]
pub mod api;
#[cfg(feature = "runner")]
pub mod bodies;
#[cfg(feature = "runner")]
pub mod bridge;
#[cfg(feature = "runner")]
pub mod bring;
#[cfg(feature = "runner")]
pub mod callers;
#[cfg(feature = "runner")]
pub mod caller;
#[cfg(feature = "runner")]
pub mod cap;
#[cfg(feature = "runner")]
pub mod child;
#[cfg(feature = "runner")]
pub mod cli;
#[cfg(feature = "runner")]
pub mod client;
#[cfg(feature = "runner")]
pub mod compiled;
#[cfg(feature = "runner")]
pub mod dbdoor;
#[cfg(feature = "runner")]
pub mod engine;
#[cfg(feature = "runner")]
pub mod fault;
#[cfg(feature = "runner")]
pub mod files;
#[cfg(feature = "runner")]
pub mod forward;
#[cfg(feature = "runner")]
pub mod functions;
#[cfg(feature = "runner")]
pub mod gate;
#[cfg(feature = "runner")]
pub mod gone;
#[cfg(feature = "runner")]
pub mod host_panic;
pub mod http;
#[cfg(feature = "runner")]
pub mod instance;
#[cfg(feature = "runner")]
pub mod jobs;
#[cfg(feature = "runner")]
pub mod leftover;
#[cfg(feature = "runner")]
pub mod limits;
#[cfg(feature = "runner")]
pub mod logs;
#[cfg(feature = "runner")]
pub mod mounts;
pub mod network;
#[cfg(feature = "runner")]
pub mod networks;
#[cfg(feature = "runner")]
pub mod notes;
#[cfg(feature = "runner")]
pub mod outside;
#[cfg(feature = "runner")]
pub mod passes;
#[cfg(feature = "runner")]
pub mod people;
#[cfg(feature = "runner")]
pub mod phprouter;
#[cfg(feature = "runner")]
pub mod phpwire;
#[cfg(feature = "runner")]
pub mod plan;
#[cfg(feature = "runner")]
pub mod ports;
#[cfg(feature = "runner")]
pub mod quota;
#[cfg(feature = "runner")]
pub mod refusals;
#[cfg(feature = "runner")]
pub mod room;
#[cfg(feature = "runner")]
pub mod runner;
#[cfg(feature = "runner")]
pub mod server;
#[cfg(feature = "runner")]
pub mod setup;
#[cfg(feature = "runner")]
pub mod sys;
#[cfg(all(feature = "runner", target_os = "macos"))]
mod sys_mac;
pub mod unit;
#[cfg(feature = "runner")]
pub mod stands;
#[cfg(feature = "runner")]
pub mod walls;
#[cfg(all(feature = "runner", any(test, target_os = "macos")))]
mod walls_mac;
#[cfg(feature = "runner")]
pub mod watchdog;
#[cfg(feature = "runner")]
pub mod ways;
#[cfg(feature = "runner")]
pub mod workers;
#[cfg(feature = "runner")]
pub mod works;
pub mod words;
#[cfg(all(test, feature = "runner"))]
#[path = "testkit_test.rs"]
pub(crate) mod testkit;

/// The version of this program, as the state and the help print it.
pub const VERSION: &str = "0.1.0";
