//! `azctl`: the control plane on your laptop (ctl), the native token server for local tests, and the dev
//! environment's load balancer and fault proxy. The node itself is `azinit` (init + s3d), linked here
//! as a library for the tests.
//!
//! - `host` feature: `ctl` (the default role), `token`
//! - `dev` feature: `lb`, `proxy`, `acme-mock`, `pay-sandbox` (the payment sandbox), the fake
//!   payment provider, `--long-lived` keys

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

#[cfg(feature = "host")]
mod ctl;
#[cfg(feature = "dev")]
mod lb;
#[cfg(feature = "dev")]
mod pay_sandbox;
#[cfg(feature = "dev")]
mod proxy;
#[cfg(feature = "host")]
mod token_native;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let code = match args.get(1).map(String::as_str) {
        #[cfg(feature = "host")]
        Some("ctl") => run(ctl::main(args[2..].to_vec())),
        #[cfg(feature = "host")]
        Some("token") => run(token_native::main(args[2..].to_vec())),
        #[cfg(feature = "dev")]
        Some("lb") => run(lb::main(args[2..].to_vec())),
        #[cfg(feature = "dev")]
        Some("proxy") => run(proxy::main(args[2..].to_vec())),
        // the local stack's ACME CA (`azctl dev up` starts it)
        #[cfg(feature = "dev")]
        Some("acme-mock") => run(ctl::testing::acme_mock::main(args[2..].to_vec())),
        // the local stack's payment sandbox (`azctl dev up` starts it)
        #[cfg(feature = "dev")]
        Some("pay-sandbox") => pay_sandbox::main(args[2..].to_vec()),
        Some("version") | Some("--version") | Some("-V") => {
            println!("azctl {}{}", azlin_proto::version(), flavour());
            0
        }
        // Every other command is a ctl command: `azctl dev up` == `azctl ctl dev up`.
        #[cfg(feature = "host")]
        Some(_) => run(ctl::main(args[1..].to_vec())),
        _ => {
            eprintln!(
                "azctl {}{}\nusage: azctl <ctl|token{}> ...",
                azlin_proto::version(),
                flavour(),
                if cfg!(feature = "dev") {
                    "|lb|proxy|acme-mock|pay-sandbox"
                } else {
                    ""
                }
            );
            2
        }
    };
    std::process::exit(code);
}

fn flavour() -> &'static str {
    if cfg!(feature = "dev") {
        " (host, dev)"
    } else {
        " (host)"
    }
}

fn run<F: std::future::Future<Output = anyhow::Result<i32>>>(f: F) -> i32 {
    azinit::util::install_crypto_provider();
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
