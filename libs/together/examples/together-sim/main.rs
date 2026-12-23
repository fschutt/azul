//! together-sim: people who write in one document at once, one process each, over real connections. Not shipped.
//!
//!     together-sim drive --dir D                  the drive of the test; its place is in D/place
//!     together-sim post --do get|put|who --place P --key K --file F --dir D
//!     together-sim person --as manager|member|link|host|invited --name N --index I --of N --dir D ...
//!     together-sim rogue --rogue reader|noise|hostile ...
//!
//! What everybody did and what they saw is in D/events, how it ended in D/final. verify.py compares them.

mod drive;
mod hands;
mod net;
mod person;
mod rogue;

fn main() {
    let mut words = std::env::args().skip(1);
    let what = words.next().unwrap_or_default();
    let mut args = person::Args::new();
    while let (Some(key), Some(value)) = (words.next(), words.next()) {
        args.insert(key.trim_start_matches('-').to_string(), value);
    }
    match what.as_str() {
        "drive" => {
            let dir = std::path::PathBuf::from(person::get(&args, "dir"));
            std::fs::create_dir_all(dir.join("folder")).expect("a folder");
            drive::serve(dir.join("folder"), person::endpoint_key(&dir), &dir.join("place"), args.get("allow").cloned(), args.get("relay").map(String::as_str));
        }
        "post" => std::process::exit(drive::post(&args)),
        "person" => person::run(&args),
        "rogue" => rogue::run(&args),
        _ => {
            eprintln!("together-sim drive | person | rogue");
            std::process::exit(2);
        }
    }
}
