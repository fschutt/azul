//! A run that was told to stop gives up at the places a change can describe (REVIEW28 RF31, library
//! half): `fleet::flash` asks before the wait, before each copy and before the script that formats
//! the disks, and `wait_port` asks at each try. The driver drops a command's future at its next
//! await; these are the places a change in the middle of an external step is not dropped at.

use std::path::Path;
use std::sync::atomic::Ordering;

use super::*;
use crate::ctl::target;

/// A run whose cancel flag is already set, entered for the test.
fn cancelled_run() -> (std::sync::Arc<crate::ctx::Run>, crate::ctx::Entered) {
    let io = crate::Io::new(std::io::sink(), std::io::sink());
    io.cancel.store(true, Ordering::Relaxed);
    crate::ctx::begin(io)
}

fn rescue_boot() -> BootDisk {
    BootDisk {
        device: "/dev/disk/by-id/nvme-boot".into(),
        data: true,
        meta: None,
    }
}

/// The wait for a rescue system opened a connection first and asked later, so a run cancelled before
/// the wait still knocked on the server (and, on an open port, went on to copy and format). A
/// listener on a local port stands for the server: a cancelled run gives up without connecting.
#[test]
fn rf31_a_cancelled_run_waits_for_no_port_and_opens_no_connection() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    {
        let (_run, _entered) = cancelled_run();
        let e = wait_port("127.0.0.1", port, "SSH", Secs::new(60)).expect_err("a cancelled run");
        assert!(format!("{e:#}").contains("cancelled"), "{e:#}");
    }
    assert!(
        matches!(
            listener.accept(),
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock
        ),
        "a connection was opened for a run that was told to stop"
    );
    // a run that goes on connects at once
    let (_run, _entered) = crate::ctx::begin(crate::Io::new(std::io::sink(), std::io::sink()));
    wait_port("127.0.0.1", port, "SSH", Secs::new(60)).expect("an open port");
    assert!(listener.accept().is_ok(), "the connection of the wait");
}

/// `flash` of a cancelled run gives up before anything: no tool is looked for, nothing is waited
/// for or copied, no script runs. The old `flash` started with the lookup of ssh and scp and the wait
/// for the rescue system (ten minutes at most), and a cancel was seen when that wait next slept.
#[test]
fn rf31_flash_of_a_cancelled_run_starts_nothing() {
    let (_run, _entered) = cancelled_run();
    let began = std::time::Instant::now();
    let e = flash(
        &target::claimed_for_test(Server::dedicated("dc1", "2345004"), "203.0.113.13"),
        Path::new("/cache/generic-x86-v1.img.zst"),
        &"ab".repeat(32),
        "",
        Path::new("/cache/node.toml"),
        &rescue_boot(),
        &["/dev/sdb".to_string()],
        Labelled::Stop,
        &[],
        "",
        &[],
        None,
        true,
        false,
    )
    .expect_err("a cancelled run");
    assert!(format!("{e:#}").contains("cancelled"), "{e:#}");
    assert!(
        began.elapsed() < std::time::Duration::from_secs(2),
        "it waited: {:?}",
        began.elapsed()
    );
}

/// The order of the places in `flash`: the first before anything, one after the wait, one before
/// each copy's successor and the last immediately before the script that formats the disks. A cut
/// between two steps is a stop, never the start of the next one.
#[test]
fn rf31_flash_asks_before_the_wait_each_copy_and_the_script_in_that_order() {
    let src = include_str!("fleet.rs");
    let body = src.split("pub fn flash(").nth(1).expect("flash");
    let body = body
        .split("\n/// How long the copy of the disk image")
        .next()
        .unwrap();
    let flat: String = body.split_whitespace().collect();
    let at = |needle: &str, from: usize| {
        flat[from..]
            .find(needle)
            .map(|i| i + from)
            .unwrap_or_else(|| panic!("flash no longer has {needle} after {from}"))
    };
    let ask = "crate::ctx::checkpoint()?;";
    let first = at(ask, 0);
    let wait = at("wait_ssh(ip,Secs::new(600))?;", first);
    let after_wait = at(ask, wait);
    let image = at("copy_image.args(&opts)", after_wait);
    let before_toml = at(ask, image);
    let toml = at("copy_toml.args(&opts)", before_toml);
    let before_script = at(ask, toml);
    let script = at("provision.args(&opts)", before_script);
    assert!(
        first < wait && wait < after_wait && after_wait < image,
        "ask, wait, ask, copy the image"
    );
    assert!(
        image < before_toml && before_toml < toml && toml < before_script && before_script < script,
        "ask before node.toml and before the script"
    );
    // and nothing sits between the last question and the script's start
    assert!(
        flat[before_script..script].len() < 60,
        "{}",
        &flat[before_script..script]
    );
}
