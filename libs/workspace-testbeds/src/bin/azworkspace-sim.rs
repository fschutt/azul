//! `azworkspace-sim`: the simulators of Azlin Workspace as one program, for a person at a keyboard.
//!
//! ```text
//! azworkspace-sim stack [--provider cloudflare|godaddy|other] [--write FILE]
//! ```
//!
//! `stack` starts the local stack of the testbeds: a DNS server with the zone of `example.org`,
//! the signing service with a throw-away key, a Domain Connect provider of the kind asked for, and
//! a Cloudflare API, each on a port of `127.0.0.1`. It prints where everything is, writes the same
//! as JSON to FILE when asked (the file the tests and the app of a test build read), and runs
//! until it is stopped. Nothing leaves this machine, and nothing here is a real service.

use std::{fs, process::ExitCode, thread};

use azworkspace_testbeds::{dc_sim::Config, stack::LocalStack};

const HELP: &str = "usage:
  azworkspace-sim stack [--provider cloudflare|godaddy|other] [--write FILE]";

fn parse(args: &[String]) -> Result<(Config, Option<String>), String> {
    let mut provider = "cloudflare".to_string();
    let mut write = None;
    let mut iter = args.iter();
    while let Some(flag) = iter.next() {
        let mut value = |name: &str| iter.next().cloned().ok_or_else(|| format!("{name} needs a value"));
        match flag.as_str() {
            "--provider" => provider = value("--provider")?,
            "--write" => write = Some(value("--write")?),
            other => return Err(format!("unknown option {other}\n{HELP}")),
        }
    }
    let config = match provider.as_str() {
        "cloudflare" => Config::cloudflare(),
        "godaddy" => Config::godaddy(),
        "other" => Config::other(),
        other => return Err(format!("--provider {other:?}: cloudflare, godaddy or other")),
    };
    Ok((config, write))
}

fn stack(args: &[String]) -> Result<(), String> {
    let (provider, write) = parse(args)?;
    let stack = LocalStack::start(provider)?;
    let json = stack.config.to_json();
    if let Some(path) = &write {
        fs::write(path, &json).map_err(|e| format!("cannot write {path}: {e}"))?;
        println!("wrote {path}");
    }
    println!("{json}");
    println!("READY");
    // The servers run in their own threads; this one waits until the process is stopped.
    loop {
        thread::park();
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.split_first() {
        Some((command, rest)) if command == "stack" => stack(rest),
        Some((command, _)) if matches!(command.as_str(), "--help" | "-h" | "help") => {
            println!("{HELP}");
            Ok(())
        }
        _ => Err(HELP.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("azworkspace-sim: {message}");
            ExitCode::from(2)
        }
    }
}
