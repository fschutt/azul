//! azctl as a library: the control plane on your laptop (ctl), the native token server for local
//! tests, and the dev environment's load balancer and fault proxy. The azctl CLI (src/main.rs)
//! and the AzCtl GUI both call [`run`]: the CLI with the process's stdio, the GUI on a job thread
//! per command with writers of its own ([`Io`]). The node itself is `azinit` (init + s3d), linked
//! here as a library for the tests.
//!
//! - `host` feature: `ctl` (the default role), `token`
//! - `dev` feature: `dev-lb` (the local load balancer), `proxy`, `acme-mock`, `pay-sandbox` (the
//!   payment sandbox), `local-db` (the stand-in for Turso), `mock-host` (the WebDAV stand-in,
//!   the test webhook and the watcher's tick), `s3d` (a process-mode node), the fake payment
//!   provider, `--long-lived` keys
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
// ARCH30-3: the one place the test targets are excused (scripts/lints.py counts every other call): a test asks the file system it just
// built, and a failed stat fails its assertion. Production code is not under it: the lib built without `cfg(test)` still reports.
#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        reason = "a test asserts on the files it made: a failed stat fails the assertion"
    )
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
#[cfg(feature = "local")]
mod lb;
// the local stack's stand-in for Turso (`azctl local-db`); its tests run in every test build
#[cfg(any(test, feature = "local"))]
#[cfg_attr(not(feature = "local"), allow(dead_code))]
mod localdb;
// the off-site WebDAV stand-in, and the mock host that runs the stack's test stand-ins on its
// threads (`azctl mock-host`)
#[cfg(any(test, feature = "local"))]
#[cfg_attr(not(feature = "local"), allow(dead_code))]
mod davmock;
#[cfg(any(test, feature = "local"))]
#[cfg_attr(not(feature = "local"), allow(dead_code))]
mod mocks;
// the tests read its arguments too (devenv_tests)
#[cfg(any(test, feature = "local"))]
#[cfg_attr(not(feature = "local"), allow(dead_code))]
mod pay_sandbox;
#[cfg(feature = "local")]
mod proxy;
#[cfg(feature = "host")]
mod proxy_doc;
#[cfg(feature = "host")]
mod token_native;

pub use ctx::{Io, SelfCommand, CANCELLED};

/// Typed calls (`status`, `images`, `silences`): the CLI's own structs instead of its JSON.
#[cfg(feature = "host")]
pub use ctl::api;

/// The roles that are servers of their own: they install a process-wide logger and run until
/// their process ends, so they run only in a process of their own ([`Io::owns_process`]). They
/// are dispatched before the ctl commands, so none may take a command's name (`lb` is the
/// operator's Cloudflare command; the local balancer is `dev-lb`).
const SERVER_ROLES: [&str; 9] = [
    "token",
    "dev-lb",
    "proxy",
    "acme-mock",
    "pay-sandbox",
    "local-db",
    "mock-host",
    "node-keeper",
    "s3d",
];

/// The stack a run works on: the size of the CLI's main thread. clap's parsers of the whole
/// command tree take more than the 2 MiB of a spawned thread in a debug build, and a command's
/// future lives on the stack while the runtime drives it.
const RUN_STACK: usize = 8 * 1024 * 1024;

/// Runs `azctl <args>` (`args` without the program name) with `io`: its exit code. A
/// [`CANCELLED`] run of a command that only reads printed no document; one that changed something
/// and ended itself at a checkpoint printed its error document (what it had changed: `completed`,
/// `next`) before it returned [`CANCELLED`]. The run works on a thread of its own with
/// [`RUN_STACK`], so any thread of the caller may start it. On Linux `s3d` runs on the thread of the
/// caller, and wants to be the only one ([`node`]).
pub fn run(args: Vec<String>, io: Io) -> i32 {
    #[cfg(all(feature = "local", target_os = "linux"))]
    if args.first().is_some_and(|role| role == "s3d") {
        let (_run, _entered) = ctx::begin(io);
        return dispatch(args);
    }
    // the run is handed over once its thread exists, so a thread the system refuses can still
    // be told on the run's own stderr
    let (hand, take) = std::sync::mpsc::channel::<(Vec<String>, Io)>();
    let worker = std::thread::Builder::new()
        .name("azctl run".to_string())
        .stack_size(RUN_STACK)
        .spawn(move || {
            let Ok((args, io)) = take.recv() else {
                return 2;
            };
            let (_run, _entered) = ctx::begin(io);
            dispatch(args)
        });
    match worker {
        Ok(handle) => {
            // the receiver lives until the thread has it: a send fails only if the thread died
            let _ = hand.send((args, io));
            match handle.join() {
                Ok(code) => code,
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        Err(e) => {
            use std::io::Write;
            let mut io = io;
            let _ = writeln!(io.stderr, "error: no thread for the run: {e}");
            1
        }
    }
}

/// A process-mode node of the local environment: azinit's S3 server, linked here, so no second
/// binary is needed (`dev up --processes` starts it as `azctl s3d`). On Linux it closes its locks
/// before the runtime starts (`azinit::init::locks`). They hold for the thread that closes them and
/// for those that it starts, so a process with a second thread is refused.
#[cfg(feature = "local")]
fn node(args: &[String]) -> i32 {
    // as the image's s3d: a guarded request may unwind, any other panic aborts (M05)
    azinit::util::panics::install();
    // a dev build runs any node (the suites'); what ships runs the local cluster's only
    let begun = azinit::s3d::begin_local(args, azinit::s3d::LocalNodes::as_built());
    ctx::block_on(async move { azinit::s3d::main_local(begun?).await })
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
        #[cfg(feature = "local")]
        Some("dev-lb") => ctx::block_on(lb::main(tail(&args))),
        #[cfg(feature = "local")]
        Some("proxy") => ctx::block_on(proxy::main(tail(&args))),
        // the local stack's ACME CA (`azctl dev up` starts it)
        #[cfg(feature = "local")]
        Some("acme-mock") => ctx::block_on(ctl::testing::acme_mock::main(tail(&args))),
        // the local stack's payment sandbox (`azctl dev up` starts it)
        #[cfg(feature = "local")]
        Some("pay-sandbox") => pay_sandbox::main(tail(&args)),
        // the local stack's databases without sqld (`azctl dev up` starts it)
        #[cfg(feature = "local")]
        Some("local-db") => ctx::block_on(localdb::main(tail(&args))),
        // the stack's test stand-ins on threads of one process: the off-site WebDAV stand-in,
        // the watcher's test webhook and its tick (`dev up` and the stack start it)
        #[cfg(feature = "local")]
        Some("mock-host") => ctx::block_on(mocks::host_main(tail(&args))),
        // starts a node of the local environment again as the release it ended for (`dev up` starts it)
        #[cfg(feature = "local")]
        Some(ctl::keeper::ROLE) => match ctl::keeper::main(&tail(&args)) {
            Ok(code) => code,
            Err(e) => {
                errln!("error: {e:#}");
                2
            }
        },
        #[cfg(feature = "local")]
        Some("s3d") => node(&tail(&args)),
        Some("version") | Some("--version") | Some("-V") => {
            outln!("azctl {VERSION}{}", flavour());
            0
        }
        // Every other command is a ctl command: `azctl dev up` == `azctl ctl dev up`.
        #[cfg(feature = "host")]
        Some(_) => ctx::block_on(ctl::main(args)),
        _ => {
            errln!(
                "azctl {VERSION}{}\nusage: azctl <ctl|token{}> ...",
                flavour(),
                if cfg!(feature = "local") {
                    "|dev-lb|proxy|acme-mock|pay-sandbox|local-db|mock-host|node-keeper|s3d"
                } else {
                    ""
                }
            );
            2
        }
    }
}

/// Whether `addr` (`<ip>:<port>`) is an address of this computer alone.
#[cfg(any(test, feature = "local"))]
fn is_loopback(addr: &str) -> bool {
    addr.parse::<std::net::SocketAddr>()
        .is_ok_and(|a| a.ip().is_loopback())
}

/// The servers of the test cluster (its load balancer, databases, CA and stand-ins) check nobody, so
/// what is shipped serves them to this computer alone. A dev build's suites also serve virtual
/// machines.
///
/// # Errors
/// An address beyond this computer, in a build without `dev`.
#[cfg(any(test, feature = "local"))]
#[cfg_attr(not(feature = "local"), allow(dead_code))]
pub(crate) fn this_computer_only(what: &str, addr: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        cfg!(feature = "dev") || is_loopback(addr),
        "{what}: {addr} is not an address of this computer alone (127.0.0.1:<port>)"
    );
    Ok(())
}

/// The arguments after the role.
fn tail(args: &[String]) -> Vec<String> {
    args.get(1..).map(<[String]>::to_vec).unwrap_or_default()
}

/// azctl's own version. It is a program of a person's computer and no part of an image, whose programs have
/// the image's version ([`azlin_proto::version`]).
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

fn flavour() -> &'static str {
    if cfg!(feature = "dev") {
        " (host, dev)"
    } else {
        " (host)"
    }
}

#[cfg(all(test, feature = "host"))]
mod tests {
    use clap::CommandFactory;

    #[test]
    fn the_test_cluster_s_servers_are_for_this_computer_alone() {
        for good in ["127.0.0.1:9000", "127.8.0.1:1", "[::1]:9000"] {
            assert!(super::is_loopback(good), "{good}");
            assert!(super::this_computer_only("x", good).is_ok());
        }
        for bad in [
            "0.0.0.0:9000",
            "[::]:9000",
            "192.0.2.1:9000",
            "localhost:9000",
            ":9000",
            "",
        ] {
            assert!(!super::is_loopback(bad), "{bad}");
            let refused = super::this_computer_only("x", bad).is_err();
            assert_eq!(refused, !cfg!(feature = "dev"), "{bad}");
        }
    }

    /// Every one of those servers asks before it binds an address it was given: as many questions as
    /// there are such binds in the file, so a new one without its question fails here.
    #[test]
    fn every_server_of_the_test_cluster_asks_before_it_binds() {
        for (file, text) in [
            ("lb.rs", include_str!("lb.rs")),
            ("proxy.rs", include_str!("proxy.rs")),
            ("localdb.rs", include_str!("localdb.rs")),
            ("davmock.rs", include_str!("davmock.rs")),
            ("mocks.rs", include_str!("mocks.rs")),
            (
                "ctl/testing/acme_mock.rs",
                include_str!("ctl/testing/acme_mock.rs"),
            ),
        ] {
            let code = azlin_proto::pins::source::code(text);
            let binds = code
                .lines()
                .filter(|l| l.contains("TcpListener::bind(") && !l.contains("bind((\"127.0.0.1\""))
                .count();
            let asked = code.matches("crate::this_computer_only(").count();
            assert!(
                binds > 0,
                "{file}: this test looks for `TcpListener::bind(`"
            );
            assert_eq!(asked, binds, "{file}");
        }
    }

    /// A server role is dispatched before the ctl commands, so a role named like a command would
    /// hide that command whenever it comes first (`azctl lb sync`).
    #[test]
    fn no_server_role_hides_a_ctl_command() {
        let cli = super::ctl::Cli::command();
        for sub in cli.get_subcommands() {
            assert!(
                !super::SERVER_ROLES.contains(&sub.get_name()),
                "the server role {} hides `azctl {}`",
                sub.get_name(),
                sub.get_name()
            );
        }
    }
}
