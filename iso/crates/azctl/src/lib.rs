//! azctl as a library: the control plane on your laptop (ctl), the native token server for local
//! tests, and the dev environment's load balancer and fault proxy. The azctl CLI (src/main.rs)
//! and the AzCtl GUI both call [`run`]: the CLI with the process's stdio, the GUI on a job thread
//! per command with writers of its own ([`Io`]). The node itself is `azinit` (init + s3d), linked
//! here as a library for the tests.
//!
//! - `host` feature: `ctl` (the default role), `token`
//! - `dev` feature: `lb`, `proxy`, `acme-mock`, `pay-sandbox` (the payment sandbox), the fake
//!   payment provider, `--long-lived` keys
//!
//! A run never ends the process and never prints past its [`Io`]: help and usage errors come
//! back as exit codes, and a run's variables, `--json` state and HTTP client are its own
//! (the run context, `ctx`).

#![deny(unsafe_code)]
// A CLI may stop with an error, never with a panic (REVIEW-AZCTL-2026-10 L1). The `testing`
// suites (the dev harness, where a panic is a failed check) opt out in ctl/mod.rs.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]
#![allow(
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::large_enum_variant
)]

// The run's own `println!` and friends: they write to the run's writers (`ctx`), so a command
// running inside the GUI never prints to the GUI's terminal. Defined before the modules, so
// every module sees them.

/// A line on the run's stdout (`println!`).
macro_rules! outln {
    () => {
        $crate::ctx::out_line("")
    };
    ($($arg:tt)*) => {
        $crate::ctx::out_line(&format!($($arg)*))
    };
}

/// Text on the run's stdout (`print!`).
macro_rules! out_text {
    ($($arg:tt)*) => {
        $crate::ctx::out_str(&format!($($arg)*))
    };
}

/// A line on the run's stderr (`eprintln!`).
macro_rules! errln {
    () => {
        $crate::ctx::err_line("")
    };
    ($($arg:tt)*) => {
        $crate::ctx::err_line(&format!($($arg)*))
    };
}

/// Text on the run's stderr (`eprint!`).
macro_rules! err_text {
    ($($arg:tt)*) => {
        $crate::ctx::err_str(&format!($($arg)*))
    };
}

mod ctx;
/// The local test environment's settings (paths, services, VMs, the presets' shapes) and where
/// discovery finds what is not set.
pub mod localcfg;
/// The local stack as one thing: its parts, the order they start in, their addresses on the port
/// base, and the state each part and the whole stack is in.
pub mod localstack;

#[cfg(feature = "host")]
mod ctl;
#[cfg(feature = "dev")]
mod lb;
// the local stack's stand-in for Turso (`azctl local-db`); its tests run in every test build
#[cfg(any(test, feature = "dev"))]
#[cfg_attr(not(feature = "dev"), allow(dead_code))]
mod localdb;
// the off-site WebDAV stand-in, and the mock host that runs the stack's test stand-ins on its
// threads (`azctl mock-host`)
#[cfg(any(test, feature = "dev"))]
#[cfg_attr(not(feature = "dev"), allow(dead_code))]
mod davmock;
#[cfg(any(test, feature = "dev"))]
#[cfg_attr(not(feature = "dev"), allow(dead_code))]
mod mocks;
#[cfg(feature = "dev")]
mod pay_sandbox;
#[cfg(feature = "dev")]
mod proxy;
#[cfg(feature = "host")]
mod token_native;

pub use ctx::{Io, SelfCommand, CANCELLED};

/// Typed calls (`status`, `images`, `silences`): the CLI's own structs instead of its JSON.
#[cfg(feature = "host")]
pub use ctl::api;

/// The roles that are servers of their own: they install a process-wide logger and run until
/// their process ends, so they run only in a process of their own ([`Io::owns_process`]).
const SERVER_ROLES: [&str; 8] = [
    "token",
    "lb",
    "proxy",
    "acme-mock",
    "pay-sandbox",
    "local-db",
    "mock-host",
    "s3d",
];

/// Runs `azctl <args>` (`args` without the program name) with `io`: its exit code. A
/// [`CANCELLED`] run printed no document.
pub fn run(args: Vec<String>, io: Io) -> i32 {
    let (_run, _entered) = ctx::begin(io);
    dispatch(args)
}

/// The role `args` names, run.
fn dispatch(args: Vec<String>) -> i32 {
    let role = args.first().cloned();
    if let Some(r) = role.as_deref().filter(|r| SERVER_ROLES.contains(r)) {
        if !ctx::owns_process() {
            errln!(
                "azctl {r} is a server that runs as its own process (it logs for the whole \
                 process and runs until the process ends): start it as a child process"
            );
            return 2;
        }
    }
    // rustls needs a process-wide crypto provider before the first TLS handshake; installing it
    // again (a second run, a program that installed it) changes nothing
    azinit::util::install_crypto_provider();
    match role.as_deref() {
        #[cfg(feature = "host")]
        Some("ctl") => ctx::block_on(ctl::main(tail(&args))),
        #[cfg(feature = "host")]
        Some("token") => ctx::block_on(token_native::main(tail(&args))),
        #[cfg(feature = "dev")]
        Some("lb") => ctx::block_on(lb::main(tail(&args))),
        #[cfg(feature = "dev")]
        Some("proxy") => ctx::block_on(proxy::main(tail(&args))),
        // the local stack's ACME CA (`azctl dev up` starts it)
        #[cfg(feature = "dev")]
        Some("acme-mock") => ctx::block_on(ctl::testing::acme_mock::main(tail(&args))),
        // the local stack's payment sandbox (`azctl dev up` starts it)
        #[cfg(feature = "dev")]
        Some("pay-sandbox") => pay_sandbox::main(tail(&args)),
        // the local stack's databases without sqld (`azctl dev up` starts it)
        #[cfg(feature = "dev")]
        Some("local-db") => ctx::block_on(localdb::main(tail(&args))),
        // the stack's test stand-ins on threads of one process: the off-site WebDAV stand-in,
        // the watcher's test webhook and its tick (`dev up` and the stack start it)
        #[cfg(feature = "dev")]
        Some("mock-host") => ctx::block_on(mocks::host_main(tail(&args))),
        // a process-mode node of the local environment: azinit's S3 server, linked here, so no
        // second binary is needed (`dev up --processes` starts it as `azctl s3d`)
        #[cfg(feature = "dev")]
        Some("s3d") => ctx::block_on(azinit::s3d::main(tail(&args))),
        Some("version") | Some("--version") | Some("-V") => {
            outln!("azctl {}{}", azlin_proto::version(), flavour());
            0
        }
        // Every other command is a ctl command: `azctl dev up` == `azctl ctl dev up`.
        #[cfg(feature = "host")]
        Some(_) => ctx::block_on(ctl::main(args)),
        _ => {
            errln!(
                "azctl {}{}\nusage: azctl <ctl|token{}> ...",
                azlin_proto::version(),
                flavour(),
                if cfg!(feature = "dev") {
                    "|lb|proxy|acme-mock|pay-sandbox|local-db|mock-host|s3d"
                } else {
                    ""
                }
            );
            2
        }
    }
}

/// The arguments after the role.
fn tail(args: &[String]) -> Vec<String> {
    args.get(1..).map(<[String]>::to_vec).unwrap_or_default()
}

fn flavour() -> &'static str {
    if cfg!(feature = "dev") {
        " (host, dev)"
    } else {
        " (host)"
    }
}
