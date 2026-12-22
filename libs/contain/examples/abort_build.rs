//! The wall in a program as it is shipped: `cargo test` always unwinds, so the tests of this crate
//! can only imitate `panic = "abort"`. CI runs this in the release profile.
//!
//! ```text
//! cargo run --release -p azlin-contain --example abort_build           # ends with 0
//! cargo run --release -p azlin-contain --example abort_build -- other  # is aborted
//! ```

use std::process::ExitCode;

fn main() -> ExitCode {
    if cfg!(panic = "unwind") {
        eprintln!("this build unwinds: run it with --release");
        return ExitCode::from(2);
    }
    let index = std::env::args().count() + 7;
    if std::env::args().nth(1).as_deref() == Some("other") {
        // Set the hook first, then panic on a thread that belongs to no work.
        let _ = azlin_contain::run(|_: &azlin_contain::Parts<()>| (), |()| true);
        let ended = std::thread::spawn(move || [0u8; 4][index]).join();
        eprintln!("a panic outside the wall did not end the program: {ended:?}");
        return ExitCode::SUCCESS;
    }
    for on_a_second_thread in [false, true] {
        let result = azlin_contain::run(
            move |_: &azlin_contain::Parts<()>| {
                if on_a_second_thread {
                    let (tell, hear) = std::sync::mpsc::channel();
                    azlin_contain::spawn(Box::new(move || {
                        let _ = tell.send([0u8; 4][index]);
                    }));
                    return hear.recv().unwrap_or(0);
                }
                [0u8; 4][index]
            },
            |()| true,
        );
        match result {
            Err(azlin_contain::Fault::Panicked(place)) => println!("contained: {place}"),
            other => {
                eprintln!("no panic was reported: {other:?}");
                return ExitCode::FAILURE;
            }
        }
    }
    println!("still here");
    ExitCode::SUCCESS
}
