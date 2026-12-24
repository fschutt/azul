//! The azrun program: see `azrun help`.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(feature = "runner")]
    if let Some(code) = azrun::cli::first(&args) {
        std::process::exit(code);
    }
    std::process::exit(azrun::cli::run(&args));
}
