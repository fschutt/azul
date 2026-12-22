//! RF28 skeleton: the interface registry is complete from three sides (pair tests, `/run/azlin`
//! paths, outbound primitives of init).

use std::collections::BTreeSet;

use crate::interfaces::{owner_of, INTERFACES, PAIR_TESTS_TODO};
use crate::pins::gate::{self, Allow, Needle, Root};
use crate::pins::source;

#[test]
fn the_interfaces_are_named_once_and_describe_both_halves() {
    let mut names = BTreeSet::new();
    let mut tests = BTreeSet::new();
    for i in INTERFACES {
        assert!(names.insert(i.name), "{}: twice", i.name);
        assert!(
            tests.insert(i.pair_test),
            "{}: the pair test is shared",
            i.name
        );
        assert!(!i.server.is_empty() && !i.client.is_empty(), "{}", i.name);
        for p in i.paths {
            assert!(p.starts_with("/run/azlin"), "{}: {p}", i.name);
        }
    }
    assert!(INTERFACES.len() >= 9, "AR4-1 lists nine");
    for (name, lane) in PAIR_TESTS_TODO {
        assert!(INTERFACES.iter().any(|i| i.name == *name), "{name}");
        assert!(lane.starts_with("B30-"), "{name}: {lane}");
    }
}

/// Each interface names a pair test that exists, except the ones listed as not written yet; a
/// pair test that exists but is still listed must leave the list (it only shrinks).
#[test]
fn every_interface_names_a_test_that_exists() {
    let fns = crate::ar3_gates_tests::all_fn_names();
    assert!(fns.contains(
        "a_needle_finds_its_planted_case_and_not_its_clean_one_nor_in_tests_or_comments"
    ));
    let mut missing = BTreeSet::new();
    for i in INTERFACES {
        if !fns.contains(i.pair_test) {
            missing.insert(i.name);
        }
    }
    let todo: BTreeSet<&str> = PAIR_TESTS_TODO.iter().map(|(n, _)| *n).collect();
    let unlisted: Vec<_> = missing.difference(&todo).collect();
    let written: Vec<_> = todo.difference(&missing).collect();
    assert!(
        unlisted.is_empty(),
        "interfaces whose pair test does not exist and is not in PAIR_TESTS_TODO: {unlisted:?}"
    );
    assert!(
        written.is_empty(),
        "pair tests that exist now: take them out of PAIR_TESTS_TODO: {written:?}"
    );
    assert!(
        todo.len() <= 13,
        "PAIR_TESTS_TODO only shrinks (13 at the start of round 30)"
    );
}

/// Every `/run/azlin/...` path the node's code names is one an interface owns. A new shared file
/// or directory is a row in `INTERFACES` with its pair test.
#[test]
fn every_run_azlin_path_belongs_to_an_interface() {
    let files = gate::files(&[Root {
        dir: "iso/crates/azinit/src",
        min_files: 100,
    }]);
    let mut seen = BTreeSet::new();
    let mut orphans = Vec::new();
    for f in &files {
        for t in source::lex(&f.text) {
            if let source::Tok::Str(s) = t {
                if s == "/run/azlin" {
                    continue; // the root itself: no interface owns it, all of them live under it
                }
                if s.starts_with("/run/azlin/") {
                    seen.insert(s.clone());
                    if owner_of(&s).is_none() {
                        orphans.push(format!("{}: {s}", f.rel));
                    }
                }
            }
        }
    }
    assert!(seen.len() >= 8, "the scan found the node's paths: {seen:?}");
    assert!(
        orphans.is_empty(),
        "paths under /run/azlin that no interface owns (add the interface and its pair test):\n{}",
        orphans.join("\n")
    );
    // and an interface's path is named by some program (a row read from nothing is stale)
    for i in INTERFACES {
        for p in i.paths {
            assert!(
                seen.iter()
                    .any(|s| s == p || s.starts_with(&format!("{p}/"))),
                "{}: no program names {p}",
                i.name
            );
        }
    }
}

/// RF28 `contract_every_outbound_primitive_in_init_is_declared`: the network clients and the child
/// processes of init, counted per file against the interface each serves. A new one cannot be
/// added without naming the interface, and so its pair test.
#[test]
fn contract_every_outbound_primitive_in_init_is_declared() {
    // the gate reads a crate (a root is a crate's src, a package or a directory of packages): init's
    // files are the ones of the crate under init/
    const ROOTS: [Root; 1] = [Root {
        dir: "iso/crates/azinit/src",
        min_files: 100,
    }];
    let needles = vec![
        Needle::text(
            "TcpStream::connect",
            &["let s = TcpStream::connect_timeout(&addr, d)?;"],
            &["let s = listener.accept()?;"],
        ),
        Needle::text(
            "UdpSocket::bind",
            &["let sock = UdpSocket::bind(local)?;"],
            &["let sock = socket.recv()?;"],
        ),
        Needle::text(
            "Command::new(",
            &["let c = std::process::Command::new(MKFS);"],
            &["let c = Commander::run(MKFS);"],
        ),
    ];
    gate::self_test(&needles);
    let init: Vec<_> = gate::files(&ROOTS)
        .into_iter()
        .filter(|f| f.rel.starts_with("iso/crates/azinit/src/init/"))
        .collect();
    assert!(init.len() >= 20, "init's files: {}", init.len());
    let allows = [
        Allow::exactly(
            "iso/crates/azinit/src/init/config.rs",
            "TcpStream::connect",
            1,
            "cloud-metadata",
        ),
        Allow::exactly(
            "iso/crates/azinit/src/init/net.rs",
            "UdpSocket::bind",
            1,
            "dhcp",
        ),
        Allow::exactly(
            "iso/crates/azinit/src/init/sntp.rs",
            "UdpSocket::bind",
            1,
            "sntp",
        ),
        Allow::exactly(
            "iso/crates/azinit/src/init/format.rs",
            "Command::new(",
            1,
            "mkfs",
        ),
        Allow::exactly(
            "iso/crates/azinit/src/init/supervisor.rs",
            "Command::new(",
            1,
            "children",
        ),
    ];
    // every `why` is an interface
    for a in &allows {
        assert!(INTERFACES.iter().any(|i| i.name == a.why), "{}", a.why);
    }
    let found = gate::hits(&init, &needles);
    let wrong = gate::judge(&found, &allows);
    assert!(
        wrong.is_empty(),
        "contract_every_outbound_primitive_in_init_is_declared: {} finding(s):\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
