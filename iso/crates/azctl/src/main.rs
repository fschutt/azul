//! `azctl`: the one binary (D14). The role comes from `argv[1]`, or PID 1 means `init`.
//!
//! - image build (no features): `init`, `s3d`
//! - `host` feature: `ctl`, `token`
//! - `dev` feature: `lb`, the fake payment provider, `--long-lived` keys

#![deny(unsafe_code)]
// Pieces land milestone by milestone; the dead-code gate is lifted again in the final cleanup pass.
#![allow(dead_code)]
#![allow(
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::large_enum_variant
)]

#[cfg(feature = "host")]
mod ctl;
#[cfg(target_os = "linux")]
mod init;
#[cfg(feature = "dev")]
mod lb;
#[cfg(feature = "dev")]
mod proxy;
mod s3d;
#[cfg(feature = "host")]
mod token_native;
mod util;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // PID 1 is the image's init (§4.8); `azctl init` on a host is the interactive setup (ctl).
    #[cfg(target_os = "linux")]
    if std::process::id() == 1 {
        init::main(&args[1.min(args.len())..]);
        return;
    }
    let code = match args.get(1).map(String::as_str) {
        Some("s3d") => run(s3d::main(args[2..].to_vec())),
        #[cfg(feature = "host")]
        Some("ctl") => run(ctl::main(args[2..].to_vec())),
        #[cfg(feature = "host")]
        Some("token") => run(token_native::main(args[2..].to_vec())),
        #[cfg(feature = "dev")]
        Some("lb") => run(lb::main(args[2..].to_vec())),
        #[cfg(feature = "dev")]
        Some("proxy") => run(proxy::main(args[2..].to_vec())),
        Some("version") | Some("--version") | Some("-V") => {
            println!("azctl {}{}", azlin_proto::version(), flavour());
            0
        }
        // Every other command is a ctl command: `azctl dev up` == `azctl ctl dev up`.
        #[cfg(feature = "host")]
        Some(_) => run(ctl::main(args[1..].to_vec())),
        _ => {
            eprintln!(
                "azctl {}{}\nusage: azctl <init|s3d{}> ...",
                azlin_proto::version(),
                flavour(),
                host_roles()
            );
            2
        }
    };
    std::process::exit(code);
}

fn flavour() -> &'static str {
    if cfg!(feature = "dev") {
        " (host, dev)"
    } else if cfg!(feature = "host") {
        " (host)"
    } else {
        " (image)"
    }
}

fn host_roles() -> &'static str {
    if cfg!(feature = "dev") {
        "|ctl|token|lb"
    } else if cfg!(feature = "host") {
        "|ctl|token"
    } else {
        ""
    }
}

fn run<F: std::future::Future<Output = anyhow::Result<i32>>>(f: F) -> i32 {
    util::install_crypto_provider();
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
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
