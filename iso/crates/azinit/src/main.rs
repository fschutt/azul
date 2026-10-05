//! `azinit`: the image binary. PID 1 runs `init` (§4.8); `azinit s3d ...` is the S3 server it supervises
//! (and what `azctl dev up` starts as plain processes).

#![deny(unsafe_code)]

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    #[cfg(target_os = "linux")]
    if std::process::id() == 1 || args.get(1).map(String::as_str) == Some("init") {
        azinit::init::main(&args[1.min(args.len())..]);
        return;
    }
    let code = match args.get(1).map(String::as_str) {
        Some("s3d") => run(azinit::s3d::main(args[2..].to_vec())),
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
