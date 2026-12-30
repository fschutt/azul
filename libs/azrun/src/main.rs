//! The azrun program: see `azrun help`.

azlin_system_dll::own_imports!();

fn main() {
    if let Err(error) = azlin_system_dll::system_folder_only() {
        eprintln!("azrun: Windows refused to take its libraries from its own folder only (error {error})");
        std::process::exit(1);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(feature = "runner")]
    {
        // The unit starts this program as root. Here it stops being that, before it does anything else.
        let (began, args) = azrun::range::begin(&args).unwrap_or_else(|why| {
            eprintln!("azrun: the service does not start: {why}");
            std::process::exit(1);
        });
        if let Some(code) = azrun::cli::first(args) {
            std::process::exit(code);
        }
        std::process::exit(azrun::cli::run_as(args, began));
    }
    #[cfg(not(feature = "runner"))]
    std::process::exit(azrun::cli::run(&args));
}
