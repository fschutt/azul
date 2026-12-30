//! azproxy, the mini PageProxy: the program that serves the newest verified version of a `.sdt` file as
//! plain static HTTP. See `azproxy help`, and `libs/sdt/CUT.md` for the format it reads.
//!
//! The pieces, from the bottom: `strict` (the small text files), `limits`, `config`, `place`, `store` (the state
//! folder of a proxy and the folder of each of its sites, `sites/HOST/`), `status`; `site` (a decoded version and its
//! index), `sites` (which host is which site), `http` and `server` (the listener);
//! `link` and `fetch` (a public link and how it is asked), `adopt` (the rules for taking a file, the same for a link, a
//! drive and a push), `follow` (one look at a link), `sync` (one look at a drive place), `push` (a file by hand),
//! `runner` and `serve` (the loop);
//! `records` and `control` (signed records from the owner, and what a proxy does with them);
//! `commands` (keygen, print-unit, probe, status); `home` (what the owner's computer keeps), `connect`, `networks` (the
//! proxies that get the same pages), `machines` (list, remove, update), `lan` (discover and announce on the local network),
//! `pages` (pack, push, set the mode and roll out, as functions for another program), `acme` (the client of a certificate authority
//! over ACME), `acme_site` (what a server keeps for it, what it answers to the authority, when it asks) and `acme_serve` (the loop that
//! asks and renews by itself),
//! `streams` (the standard streams of the program, not locked), `package` (`azproxy package` of a repository without azproxy.json:
//! detection, the secret scan, `.htaccess`, the SQL sites) and `sqlgate` (the normalizer and the allowlist of the SQL relay),
//! and, with the feature `install`, `remote` and `install` (the part that reaches a server over ssh).
//!
//! The library has two sides. What reads, writes, signs and sends (settings, lists, orders, packages) is there on every system. What runs on a
//! server (the listener, the loop, the relay to a database, the apps, the pages kept in memory) is there with the feature `server`, on Linux and
//! macOS. A module that has something of both keeps the first part in its own file and the second one in a file below it. A desktop app takes the
//! library without `server`; the features stand in `Cargo.toml`, one sentence for each.

#![forbid(unsafe_code)]
// A module that both sides use has things that only the server's side takes. A build with `server` still names what nobody uses.
#![cfg_attr(not(feature = "server"), allow(dead_code))]

#[cfg(all(feature = "server", not(unix)))]
compile_error!("azproxy: the feature `server` is for Linux and macOS. Build with `--no-default-features --features desktop` here.");
#[cfg(not(any(feature = "server", feature = "install")))]
compile_error!("azproxy: a build with neither `server` nor `install` does nothing. The program of a server is built with `--no-default-features --features server`.");
#[cfg(all(test, not(feature = "server")))]
compile_error!("azproxy: the tests of this library play a server, so they need the feature `server`.");

/// What a call of this library answers when it did not work: the exit status of the command line, a word, a sentence.
pub use azdrive_cli::tools::exit::Failure;
/// A network of the home: its name, its epoch, the names of its proxies.
pub use azlin_sdt::network::Network;

pub mod acme;
pub mod acme_change;
pub mod acme_dns;
pub mod acme_owner;
pub mod acme_serve;
pub mod acme_site;
pub mod address;
pub mod adopt;
pub mod alert;
pub mod answers;
#[cfg(feature = "server")]
pub mod app;
pub mod app_database;
pub mod app_jobs;
pub mod autoback;
pub mod approval;
pub mod args;
pub mod asked;
#[cfg(feature = "server")]
pub mod backstage;
pub mod bring;
pub mod builds;
pub mod changes;
pub mod check;
pub mod cert_out;
pub mod certs;
pub mod certshare;
pub mod cli;
pub mod clock;
#[cfg(feature = "server")]
pub mod coming;
pub mod commands;
pub mod config;
pub mod connect;
pub mod control;
pub mod deploykey;
pub mod der;
#[cfg(feature = "server")]
pub mod door;
#[cfg(feature = "server")]
pub mod drive;
pub mod edge;
#[cfg(feature = "server")]
pub mod ending;
pub mod fetch;
pub mod former;
pub mod firstrun;
pub mod firstrun_order;
#[cfg(feature = "server")]
pub mod follow;
pub mod help;
#[cfg(feature = "server")]
pub mod fault;
#[cfg(feature = "server")]
pub mod functions;
#[cfg(feature = "server")]
pub mod given;
pub mod home;
pub mod lock;
pub mod servers;
pub mod http;
pub mod http2;
#[cfg(feature = "install")]
pub mod app_install;
#[cfg(feature = "install")]
pub mod install;
pub mod server_program;
#[cfg(feature = "install")]
pub mod fleet;
#[cfg(feature = "install")]
pub mod upgrade;
pub mod certlook;
#[cfg(feature = "install")]
pub mod home_import;
pub mod issue;
#[cfg(feature = "server")]
mod h2;
#[cfg(all(feature = "server", target_os = "linux"))]
mod hot;
#[cfg(feature = "server")]
pub mod kept;
/// The one form of JSON for a person, shared with azci.
pub use azlin_agent_kit::json;
pub mod keychain;
pub mod lan;
pub mod limits;
#[cfg(feature = "server")]
pub mod line;
pub mod line_command;
pub mod link;
#[cfg(all(feature = "server", any(test, feature = "link-sim")))]
pub mod link_sim;
pub mod mayhave;
pub mod mcp;
pub mod memory;
pub mod folders;
#[cfg(feature = "install")]
pub mod farewell;
pub mod machines;
pub mod mesh;
pub mod networks;
pub mod netsite;
pub mod network_overview;
#[cfg(feature = "server")]
pub mod numbers;
pub mod numbers_command;
pub mod orderer;
#[cfg(feature = "server")]
pub mod outage;
pub mod outcome;
pub mod outside;
pub mod pause;
pub mod package;
pub mod packager;
pub mod repofolder;
pub mod template_parts;
pub mod pagefile;
pub mod pages;
pub mod plan;
#[cfg(feature = "server")]
pub mod preview;
pub mod peers;
pub mod place;
pub mod serverlist;
pub mod service_state;
pub mod serving;
pub mod shows;
#[cfg(feature = "server")]
pub mod pool;
pub mod position;
pub mod proxy_protocol;
pub mod pull;
pub mod push;
pub mod random;
#[cfg(feature = "server")]
pub mod rates;
pub mod records;
pub mod refresh;
pub mod relay;
pub mod released;
#[cfg(feature = "install")]
pub mod remote;
#[cfg(feature = "server")]
pub mod rollout;
#[cfg(feature = "server")]
pub mod runner;
pub mod runner_says;
#[cfg(feature = "server")]
pub mod selfsigned;
#[cfg(feature = "server")]
pub mod serve;
#[cfg(feature = "server")]
pub mod serve_command;
#[cfg(feature = "server")]
pub mod server;
pub mod site;
pub mod sitelist;
#[cfg(feature = "server")]
pub mod sites;
pub mod sqlgate;
pub mod sshkey;
pub mod status;
pub mod steer;
pub mod store;
pub mod streams;
pub mod strict;
#[cfg(feature = "server")]
pub mod sync;
pub mod takeaway;
#[cfg(feature = "server")]
pub mod takeover;
pub mod tickets;
pub mod tls;
pub mod traffic;
#[cfg(feature = "server")]
pub mod typed;
pub mod unit;
pub mod unknown;
pub mod visitor;
pub mod webclient;

#[cfg(test)]
#[path = "ca_test.rs"]
mod ca;
#[cfg(test)]
#[path = "fixtures_test.rs"]
mod fixtures;
#[cfg(test)]
use azlin_tls_server::pki;
#[cfg(all(test, feature = "install"))]
#[path = "scripted_test.rs"]
mod scripted;
#[cfg(all(test, feature = "install", unix))]
#[path = "shells_test.rs"]
mod shells;
