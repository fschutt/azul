//! `azul-bridge`: the Azlin Bridge's command line (see `azul_bridge::cli`). AzDrive has the same behind `AzDrive bridge`.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(azul_bridge::cli::main_of(&args, &[]));
}
