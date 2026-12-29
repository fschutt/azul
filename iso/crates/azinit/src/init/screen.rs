//! Keeps the page on the server's screen up to date (`page.rs` has an example of it), and the consoles
//! open. A thread of its own does both once a second, so the page goes on counting while init waits for
//! an address, a disk or its settings: a page whose seconds stand still is a server that hangs.

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use azlin_proto::profile::Arch;

use super::page::Facts;
use super::{log, status};
use crate::initwarn;

/// The time between two pages.
const EVERY: Duration = Duration::from_secs(1);
/// The kernel is asked for its consoles again after this many pages.
const CONSOLES_EVERY: u32 = 5;
/// The most that is read of a table of the kernel's.
const TABLE_MAX: u64 = 256 * 1024;

/// Shows the page from now on. `run` is init's run in this boot: above 0, init has crashed and was started
/// again, and the page says so (the record of the crash, which is read later, says more).
pub fn start(run: u32) {
    if run > 0 {
        status::note_fault(&format!(
            "the start program of this server crashed and was started again (time {run} of {})",
            super::MAX_RUNS
        ));
    }
    let spawned = std::thread::Builder::new().name("screen".into()).spawn(|| {
        for pages in 0u32.. {
            if pages % CONSOLES_EVERY == CONSOLES_EVERY - 1 {
                log::follow_consoles();
            }
            if let Some(facts) = facts() {
                log::show_page(&facts);
            }
            std::thread::sleep(EVERY);
        }
    });
    if let Err(e) = spawned {
        initwarn!("the screen has no page: its thread did not start ({e})");
    }
}

/// What the page says now.
fn facts() -> Option<Facts> {
    let s = status::for_screen()?;
    Some(Facts {
        version: s.version,
        processor: match Arch::of_this_build() {
            Some(Arch::X86) => "x86-64",
            Some(Arch::Arm64) => "ARM64",
            None => "an unknown processor",
        },
        node: s.node,
        addresses: addresses(&table("/proc/net/fib_trie"), &table("/proc/net/if_inet6")),
        step: s.step,
        step_for: s.step_for,
        // `start.rs` writes these words and no customer's data is in them; the scrubber is for the day
        // when somebody adds a cause that has some
        waits_for: s.waits_for.map(|w| log::clean(&w)),
        fault: s.fault,
        warning: s.warning,
    })
}

/// One of the kernel's tables; empty when it cannot be read, like a kernel without IPv6.
fn table(path: &str) -> String {
    let mut text = String::new();
    if let Ok(f) = std::fs::File::open(path) {
        if f.take(TABLE_MAX).read_to_string(&mut text).is_err() {
            text.clear();
        }
    }
    text
}

/// The server's own addresses, from the kernel's routing table for IPv4 and its list for IPv6. The
/// loopback's and the link-local ones are left out: nobody reaches the server at them.
///
/// ```text
///            |-- 203.0.113.10
///               /32 host LOCAL
/// 20010db8000000000000000000000010 02 40 00 80     eth0
/// ```
fn addresses(fib_trie: &str, if_inet6: &str) -> Vec<IpAddr> {
    let mut found: Vec<IpAddr> = Vec::new();
    let mut add = |ip: IpAddr| {
        if !found.contains(&ip) {
            found.push(ip);
        }
    };
    let mut leaf: Option<Ipv4Addr> = None;
    for line in fib_trie.lines().map(str::trim) {
        if let Some(ip) = line.strip_prefix("|-- ") {
            leaf = ip.parse().ok();
        } else if line == "/32 host LOCAL" {
            if let Some(ip) = leaf.filter(|ip| !ip.is_loopback() && !ip.is_link_local()) {
                add(IpAddr::V4(ip));
            }
        }
    }
    for line in if_inet6.lines() {
        let mut fields = line.split_whitespace();
        // the address, the interface's number, the prefix's length, the scope: 00 is global
        let (Some(hex), Some("00")) = (fields.next(), fields.nth(2)) else {
            continue;
        };
        if let Ok(bits) = u128::from_str_radix(hex, 16) {
            add(IpAddr::V6(Ipv6Addr::from(bits)));
        }
    }
    found
}

#[cfg(test)]
#[path = "screen_test.rs"]
mod tests;
