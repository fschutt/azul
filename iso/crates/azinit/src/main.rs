//! `azinit`: the image binary.
//!
//! - PID 1 runs `init`
//! - `azinit s3d` is the S3 server it supervises, `azinit logship` its log shipper, and `azinit door`,
//!   `azinit rows`, `azinit copy` and `azinit keys` work beside the store (`init::children`). They take no
//!   arguments, get their settings from init and close their locks first (`init::locks`)
//! - `azctl dev up --processes` starts `azinit s3d` as plain host processes for local testing
//! - `azctl dev up` without it boots the real qemu VM images (wtih this binary as PID 1)
//!   - see iso/crates/azctl/src/ctl/dev.rs, functions `up` and `spawn_vm`

#![deny(unsafe_code)]
// PID 1 enters here: no panic paths allowed
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use azinit::contract::roles;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    // the binary unwinds (M05), but only a guarded s3d request may: any other panic aborts as
    // before. init puts its own hook on top (re-exec, then abort).
    azinit::util::panics::install();
    let args: Vec<String> = std::env::args().collect();
    #[cfg(target_os = "linux")]
    if azinit::s3d::platform::this_process_is_init()
        || args.get(1).map(String::as_str) == Some(roles::INIT)
    {
        azinit::init::main(args.get(1..).unwrap_or_default());
        return;
    }
    let rest = args.get(2..).unwrap_or_default();
    let code = match args.get(1).map(String::as_str) {
        Some(roles::S3D) => store(rest),
        #[cfg(target_os = "linux")]
        // The log shipper only sends log lines to Turso, so one thread is enough.
        Some(roles::LOGSHIP) => under_init(rest, Threads::One, azinit::init::logship::main),
        #[cfg(target_os = "linux")]
        Some(roles::DOOR) => under_init(rest, Threads::OnePerProcessor, azinit::init::door::main),
        // it waits for one database
        #[cfg(target_os = "linux")]
        Some(roles::ROWS) => under_init(rest, Threads::One, azinit::s3d::node_rows::main),
        #[cfg(target_os = "linux")]
        Some(roles::COPY) => under_init(
            rest,
            Threads::OnePerProcessor,
            azinit::s3d::offsite::program::main,
        ),
        #[cfg(target_os = "linux")]
        Some(roles::KEYS) => under_init(
            rest,
            Threads::OnePerProcessor,
            azinit::s3d::keyholder::program::main,
        ),
        // init sets the kernel's `poweroff_cmd` to this. It signals PID 1, which then shuts down in
        // order.
        #[cfg(target_os = "linux")]
        Some(roles::POWEROFF) => azinit::init::power::request_poweroff(),
        #[cfg(target_os = "linux")]
        Some(roles::DISK) => azinit::init::disk_program::read::main(rest),
        #[cfg(target_os = "linux")]
        Some(roles::FORMAT) => azinit::init::disk_program::mkfs::main(rest),
        #[cfg(target_os = "linux")]
        Some(roles::ORDER) => azinit::init::orders::program::main(rest),
        #[cfg(target_os = "linux")]
        Some(roles::PACKET) => azinit::init::net_reader::main(rest),
        #[cfg(target_os = "linux")]
        Some(roles::SETUP) => azinit::init::installer::orders::main(),
        #[cfg(target_os = "linux")]
        Some(roles::SETUP_DOOR) => azinit::init::installer::door::main(),
        Some("version") | Some("--version") | Some("-V") => {
            println!("azinit {}", azlin_proto::version());
            0
        }
        _ => {
            eprintln!(
                "azinit {}\nusage: azinit <init|s3d> ...",
                azlin_proto::version()
            );
            2
        }
    };
    std::process::exit(code);
}

/// `azinit s3d`: under init, or with arguments a node of the local test cluster. The locks are closed
/// here, before the runtime has threads: a lock holds for the thread that closes it and for those that
/// come after it.
fn store(args: &[String]) -> i32 {
    #[cfg(feature = "local")]
    if !args.is_empty() {
        let local = azinit::s3d::begin_local(args, azinit::s3d::LocalNodes::as_built());
        return match local {
            Ok(node) => run(azinit::s3d::main_local(node)),
            Err(e) => azinit::contract::exit::finish(Err(e)),
        };
    }
    if !args.is_empty() {
        return takes_no_arguments(roles::S3D);
    }
    #[cfg(target_os = "linux")]
    let code = match azinit::init::locks::begin() {
        Ok(started) => run(azinit::s3d::main(started)),
        Err(e) => azinit::contract::exit::finish(Err(e)),
    };
    #[cfg(not(target_os = "linux"))]
    let code = {
        eprintln!("error: azinit s3d runs under the init of the image, on Linux");
        2
    };
    code
}

/// How many threads a program works with.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum Threads {
    One,
    OnePerProcessor,
}

/// A program that init starts: it reads its settings, closes its locks, and then does its work. The locks are closed before the runtime has threads.
#[cfg(target_os = "linux")]
fn under_init<S, F>(
    args: &[String],
    threads: Threads,
    work: impl FnOnce(azinit::contract::started::Started<S>) -> F,
) -> i32
where
    S: azinit::init::locks::Locked,
    F: std::future::Future<Output = anyhow::Result<i32>>,
{
    if !args.is_empty() {
        return takes_no_arguments(S::ROLE);
    }
    let builder = match threads {
        Threads::One => tokio::runtime::Builder::new_current_thread(),
        Threads::OnePerProcessor => tokio::runtime::Builder::new_multi_thread(),
    };
    match azinit::init::locks::begin() {
        Ok(started) => run_on(builder, work(started)),
        Err(e) => azinit::contract::exit::finish(Err(e)),
    }
}

fn takes_no_arguments(role: &str) -> i32 {
    eprintln!(
        "error: azinit {role} takes no arguments: init gives it its settings on standard input"
    );
    2
}

fn run<F: std::future::Future<Output = anyhow::Result<i32>>>(f: F) -> i32 {
    run_on(tokio::runtime::Builder::new_multi_thread(), f)
}

fn run_on<F: std::future::Future<Output = anyhow::Result<i32>>>(
    mut builder: tokio::runtime::Builder,
    f: F,
) -> i32 {
    azinit::util::install_crypto_provider();
    let rt = match builder.enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("tokio runtime: {e}");
            return 1;
        }
    };
    // a fault of the configuration or the environment says so (78, 75); init does not roll the
    // release back for those (REVIEW28 B5-4, X-AR4-1)
    azinit::contract::exit::finish(rt.block_on(f))
}
