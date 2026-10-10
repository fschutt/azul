//! `azinit` is the only program on the storage node image. What it does depends on how it is
//! started:
//!
//! - As PID 1, or as `azinit init`, it is the init process. It sets up the machine (file systems,
//!   network, disks) and then runs the other roles below.
//! - `azinit s3d ...` is the S3 server. init starts it and restarts it when it exits.
//! - `azinit logship` sends init's logs to Turso. init starts it too.
//! - `azinit poweroff` asks PID 1 to shut the machine down cleanly.
//!
//! For local development, `azctl dev up --processes` runs `azinit s3d` as plain processes on the
//! host, and `azctl dev up` boots the full image in qemu VMs, with this binary as PID 1.

#![deny(unsafe_code)]
// This binary is PID 1, and the kernel panics when PID 1 dies. These lints forbid the usual ways to
// panic outside of tests.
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

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    #[cfg(target_os = "linux")]
    if std::process::id() == 1 || args.get(1).map(String::as_str) == Some("init") {
        azinit::init::main(args.get(1..).unwrap_or_default());
        return;
    }
    let rest = args.get(2..).map(<[String]>::to_vec).unwrap_or_default();
    let code = match args.get(1).map(String::as_str) {
        Some("s3d") => run(azinit::s3d::main(rest)),
        // The log shipper only sends log lines to Turso, so one thread is enough.
        #[cfg(target_os = "linux")]
        Some("logship") => run_on(
            tokio::runtime::Builder::new_current_thread(),
            azinit::init::logship::main(rest),
        ),
        // init sets the kernel's `poweroff_cmd` to this. It signals PID 1, which then shuts down in
        // order.
        #[cfg(target_os = "linux")]
        Some("poweroff") => azinit::init::power::request_poweroff(),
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
    match rt.block_on(f) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            1
        }
    }
}
