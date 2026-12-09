//! `azdrive`: see `examples/azlin-deliver/CONTRACT.md` for the commands, files and exit codes.

use azdrive_cli::cli::{execute, parse, run_forever, Command, Parts};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match parse(&args) {
        Ok(command) => command,
        Err(sentence) => {
            eprintln!("azdrive: {sentence}");
            std::process::exit(64);
        }
    };
    if let Command::Run(flags) = &command {
        std::process::exit(run_forever(flags, Parts::system()));
    }
    let output = execute(&command, Parts::system());
    print!("{}", output.stdout);
    eprint!("{}", output.stderr);
    std::process::exit(output.code);
}
