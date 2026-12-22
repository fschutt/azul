fn main() {
    let argv: Vec<String> = std::env::args().collect();
    if let Some(args) = azctl_gui::args::cli_args(&argv) {
        std::process::exit(azctl_gui::run_cli(args));
    }
    azctl_gui::start();
}
