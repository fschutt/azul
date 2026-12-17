//! The azrun program: see `azrun help`.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(azrun::cli::run(&args));
}
