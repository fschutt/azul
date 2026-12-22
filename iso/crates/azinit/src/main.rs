//! `azinit`: the image binary.
//!
//! - PID 1 runs `init`
//! - `azinit s3d ...` is the S3 server it supervises
//! - `azinit logship` its log shipper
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
    let rest = args.get(2..).map(<[String]>::to_vec).unwrap_or_default();
    let code = match args.get(1).map(String::as_str) {
        Some(roles::S3D) => run(azinit::s3d::main(rest)),
        // The log shipper only sends log lines to Turso, so one thread is enough.
        #[cfg(target_os = "linux")]
        Some(roles::LOGSHIP) => run_on(
            tokio::runtime::Builder::new_current_thread(),
            azinit::init::logship::main(rest),
        ),
        // init sets the kernel's `poweroff_cmd` to this. It signals PID 1, which then shuts down in
        // order.
        #[cfg(target_os = "linux")]
        Some(roles::POWEROFF) => azinit::init::power::request_poweroff(),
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
    // a fault of the configuration or the environment says so (78, 75); init does not roll the
    // release back for those (REVIEW28 B5-4, X-AR4-1)
    azinit::contract::exit::finish(rt.block_on(f))
}
