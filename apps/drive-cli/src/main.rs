//! `azdrive`: see `examples/azlin-deliver/CONTRACT.md` for the commands, files and exit codes.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(azdrive_cli::app::run(&args));
}
