//! azrun, the app runner of azproxy.
//!
//! The proxy serves files and runs no code. A site of the kind `wasix` is an app (PHP, WordPress, a Node or Python server) that this
//! program starts under Wasmer (WASIX) on a loopback port of its own, keeps healthy, and passes the requests of the proxy to.
//! One azrun process runs the apps of every site of one proxy. It speaks HTTP/1.1 on a unix socket; a request that carries
//! `X-Azrun-Site` is a request of a visitor, every other request is a call of the proxy to the runner (the paths under `/v1/`).
//!
//! The pieces, from the bottom: `sys` (the signals and the split of a process; the only unsafe code but one call in `functions::inside`), `ports` (the loopback ports of the instances), `gate`
//! (one request, job or backup at a time on a database file), `logs` (the ring and the files of a site), `limits` (the caps of the
//! runner itself), `http` (the small HTTP/1.1 reader and writer), `plan` (what sdt.toml and the proxy's announcement say, as the
//! values one instance needs), `engine` (the command line of the engine), `child` (a process in its own group, its log and its
//! memory), `host_panic` (a panic of the engine itself, told from the guest's output by the tag of the run), `mounts` (the folders of a site), `phpwire` (the start file and the settings of a PHP app), `phprouter` (the router before the one of a PHP app), `quota`, `instance` (the supervisor of one app: start, health, restart, drain),
//! `workers` (more processes of an app for requests at the same moment), `room` (the memory for them), `jobs` (wp-cron, backups), `setup` (the step that sets a new site up before its first visitor), `functions` (server functions: a sandbox for each call), `forward` (one visitor's request to the app, with the limits), `runner` (the sites and their
//! instances), `api` (the calls of the proxy), `server` (the unix socket), `client` (a call over the socket), `bridge` (what the proxy does with the runner: the tree of a version, the calls, one visitor's request) and `cli` (the program).
//!
//! The crate holds no global state: every table is a field of the value that owns it.

#![deny(unsafe_code)]

pub mod api;
pub mod bridge;
pub mod cap;
pub mod child;
pub mod cli;
pub mod client;
pub mod dbdoor;
pub mod engine;
pub mod files;
pub mod forward;
pub mod functions;
pub mod gate;
pub mod host_panic;
pub mod http;
pub mod instance;
pub mod jobs;
pub mod leftover;
pub mod limits;
pub mod logs;
pub mod mounts;
pub mod outside;
pub mod people;
pub mod phprouter;
pub mod phpwire;
pub mod plan;
pub mod ports;
pub mod quota;
pub mod room;
pub mod runner;
pub mod server;
pub mod setup;
pub mod sys;
pub mod unit;
pub mod stands;
pub mod walls;
pub mod watchdog;
pub mod workers;
#[cfg(test)]
#[path = "testkit_test.rs"]
pub(crate) mod testkit;

/// The version of this program, as the state and the help print it.
pub const VERSION: &str = "0.1.0";
