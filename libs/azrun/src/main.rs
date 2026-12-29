//! The azrun program: see `azrun help`.

azlin_system_dll::own_imports!();

fn main() {
    if let Err(error) = azlin_system_dll::system_folder_only() {
        eprintln!("azrun: Windows refused to take its libraries from its own folder only (error {error})");
        std::process::exit(1);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(feature = "runner")]
    if let Some(code) = azrun::cli::first(&args) {
        std::process::exit(code);
    }
    std::process::exit(azrun::cli::run(&args));
}
