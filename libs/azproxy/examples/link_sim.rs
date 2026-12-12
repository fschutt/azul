//! The endpoint of a public link on a loopback port, for the smoke test on a CI runner: it serves one file at
//! `/l/<id>` with the rules of `src/link_sim.rs` (strong ETag, ranges, 304), reading the file again for every request,
//! and prints one line for each request it answers.
//!
//!   link_sim --file PATH --id ID --port N
//!
//! Build: `cargo build -p azlin-azproxy --example link_sim --features link-sim`.

use std::{path::PathBuf, process::ExitCode, thread, time::Duration};

use azproxy::link_sim::{HttpSim, LinkSim};

fn usage(why: &str) -> ExitCode {
    eprintln!("link_sim: {why}\nUsage: link_sim --file PATH --id ID --port N");
    ExitCode::from(64)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut file, mut id, mut port) = (None, None, None);
    let mut at = 0;
    while at < args.len() {
        let Some(value) = args.get(at + 1) else { return usage(&format!("{} needs a value", args[at])) };
        match args[at].as_str() {
            "--file" => file = Some(PathBuf::from(value)),
            "--id" => id = Some(value.clone()),
            "--port" => match value.parse::<u16>() {
                Ok(number) if number != 0 => port = Some(number),
                _ => return usage("--port is from 1 to 65535"),
            },
            other => return usage(&format!("there is no flag {other}")),
        }
        at += 2;
    }
    let (Some(file), Some(id), Some(port)) = (file, id, port) else { return usage("--file, --id and --port are all needed") };
    let sim = LinkSim::new();
    sim.put_file(&id, file);
    let server = HttpSim::start_on(&sim, &format!("127.0.0.1:{port}"));
    println!("link_sim: {}", server.link(&id));
    let mut printed = 0;
    loop {
        let seen = sim.seen();
        for request in seen.iter().skip(printed) {
            println!("request: {request:?}");
        }
        printed = seen.len();
        thread::sleep(Duration::from_millis(200));
    }
}
