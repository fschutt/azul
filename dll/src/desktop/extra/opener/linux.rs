//! `xdg-open` finds the program of the desktop. The target is its one argument, and an address or an absolute path never begins with
//! a dash, so it is never read as an option.

use std::process::{Command, Stdio};

use azul_core::opener::Target;

pub(super) fn open(target: Target<'_>) -> bool {
    let (Target::Address(text) | Target::Path(text)) = target;
    start("xdg-open", text)
}

/// Starts `program` with its streams closed. `xdg-open` may live as long as the browser that it starts, so there is no time limit. A
/// thread waits for its end and says on stderr when it failed: `xdg-open` ends with 3 when no program takes the address.
fn start(program: &'static str, target: &str) -> bool {
    let started = Command::new(program)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match started {
        Ok(child) => child,
        Err(why) => {
            eprintln!("[azul][opener] {program} did not start: {why}");
            return false;
        }
    };
    let waits = std::thread::Builder::new()
        .name("azul-opener".to_string())
        .spawn(move || match child.wait() {
            Ok(status) if status.success() => {}
            Ok(status) => eprintln!("[azul][opener] {program}: {status}"),
            Err(why) => eprintln!("[azul][opener] {program}: {why}"),
        });
    drop(waits);
    true
}

#[cfg(test)]
#[path = "linux_test.rs"]
mod linux_test;
