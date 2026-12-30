//! The program's front door and the two units: which side an argument leads to, that the units name
//! commands that parse, and that the sandbox of each unit says what the contract promises.

use azlin_deliver::{cli as deliver, units::DELIVER};

use crate::{
    app::{route, version_text, Route, VERSION},
    cli as sync,
    units::SYNC,
};

fn args(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}

#[test]
fn the_first_argument_leads_to_a_side() {
    let a = args("deliver check --online");
    assert_eq!(route(&a), Ok(Route::Deliver(&a[1..])));
    let b = args("sync run");
    assert_eq!(route(&b), Ok(Route::Sync(&b[1..])));
    assert_eq!(route(&args("version")), Ok(Route::Version));
    assert_eq!(route(&args("deliver")), Ok(Route::Deliver(&[])));
    assert_eq!(route(&args("")), Ok(Route::Tools(&[])), "a bare azdrive shows the overview of the tools side");
    for bad in ["check", "run", "azlin-deliver", "version 1", "Deliver"] {
        assert!(route(&args(bad)).is_err(), "{bad}");
    }
}

#[test]
fn the_version_says_the_program_and_what_each_side_reads() {
    let text = version_text();
    assert!(text.starts_with(&format!("{VERSION}\n")), "{text}");
    assert!(VERSION.starts_with("azdrive 0."));
    let suite = format!("SUITES={}\n", azlin_regbase::new_key_suite().0);
    for line in [suite.as_str(), "RULES=1\n", "DROP_FILE=2\n", "LINK=2\n"] {
        assert!(text.contains(line), "{line}");
    }
}

fn lines_of(unit: &str, key: &str) -> Vec<String> {
    unit.lines()
        .filter_map(|l| l.strip_prefix(&format!("{key}=")))
        .map(str::to_string)
        .collect()
}

fn one(unit: &str, key: &str) -> String {
    let all = lines_of(unit, key);
    assert_eq!(all.len(), 1, "{key} is set {} times", all.len());
    all[0].clone()
}

#[test]
fn each_unit_runs_a_command_of_its_side_that_parses() {
    let exec = one(DELIVER, "ExecStart");
    let words = args(&exec);
    assert_eq!(words[0], "/usr/local/bin/azdrive");
    let Ok(Route::Deliver(rest)) = route(&words[1..]) else {
        panic!("{exec}")
    };
    assert!(matches!(deliver::parse(rest), Ok(deliver::Command::Run(_))));

    let exec = one(SYNC, "ExecStart");
    let words = args(&exec);
    assert_eq!(words[0], "/usr/local/bin/azdrive");
    let Ok(Route::Sync(rest)) = route(&words[1..]) else {
        panic!("{exec}")
    };
    assert!(matches!(sync::parse(rest), Ok(sync::Command::Run(_))));
}

#[test]
fn the_two_units_run_as_two_users_in_one_group_of_the_spool() {
    assert_eq!(one(DELIVER, "User"), "azlin-deliver");
    assert_eq!(one(SYNC, "User"), "azlin-sync");
    assert_eq!(one(DELIVER, "SupplementaryGroups"), "azlin");
    assert_eq!(one(SYNC, "SupplementaryGroups"), "azlin");
    assert_ne!(one(DELIVER, "Group"), one(SYNC, "Group"));
}

#[test]
fn the_deliver_unit_cannot_reach_the_network_and_the_sync_unit_can() {
    assert_eq!(one(DELIVER, "IPAddressDeny"), "any");
    assert_eq!(one(DELIVER, "IPAddressAllow"), "localhost");
    assert!(lines_of(SYNC, "IPAddressDeny").is_empty());
    assert!(lines_of(SYNC, "IPAddressAllow").is_empty());
    assert_eq!(one(SYNC, "ConditionPathExists"), "/etc/azlin/drive.json");
    assert_eq!(one(DELIVER, "ConditionPathExists"), "/etc/azlin/drop.json");
}

#[test]
fn each_side_sees_only_its_own_files() {
    let words = |unit: &str, key: &str| -> Vec<String> {
        one(unit, key)
            .split_whitespace()
            .map(str::to_string)
            .collect()
    };
    let deliver_write = words(DELIVER, "ReadWritePaths");
    let sync_write = words(SYNC, "ReadWritePaths");
    assert_eq!(
        deliver_write,
        ["/var/lib/azlin/spool", "/var/lib/azlin/state"]
    );
    assert_eq!(sync_write, ["/var/lib/azlin/spool", "/var/lib/azlin/sync"]);
    let deliver_hidden = words(DELIVER, "InaccessiblePaths");
    for path in [
        "/etc/azlin/drive.json",
        "/etc/azlin/drive.credentials.json",
        "/var/lib/azlin/sync",
    ] {
        // "-": a path that is not there is no reason not to start
        assert!(deliver_hidden.contains(&format!("-{path}")), "{path}");
    }
    let sync_hidden = words(SYNC, "InaccessiblePaths");
    for path in [
        "/etc/azlin/mailboxes",
        "/etc/azlin/rules.json",
        "/var/lib/azlin/state",
    ] {
        assert!(sync_hidden.contains(&format!("-{path}")), "{path}");
    }
    // Only the spool is written by both: a side never writes the state of the other.
    assert!(!deliver_write.contains(&"/var/lib/azlin/sync".to_string()));
    assert!(!sync_write.contains(&"/var/lib/azlin/state".to_string()));
}

#[test]
fn both_units_carry_the_sandbox_the_contract_promises() {
    for (name, unit) in [("deliver", DELIVER), ("sync", SYNC)] {
        for (key, value) in [
            ("NoNewPrivileges", "true"),
            ("CapabilityBoundingSet", ""),
            ("AmbientCapabilities", ""),
            ("SystemCallFilter", "@system-service"),
            ("SystemCallArchitectures", "native"),
            ("MemoryDenyWriteExecute", "true"),
            ("LockPersonality", "true"),
            ("RestrictSUIDSGID", "true"),
            ("RestrictNamespaces", "true"),
            ("RestrictAddressFamilies", "AF_INET AF_INET6"),
            ("ProtectSystem", "strict"),
            ("ProtectHome", "true"),
            ("PrivateTmp", "true"),
            ("PrivateDevices", "true"),
            ("ProtectKernelTunables", "true"),
            ("ProtectKernelModules", "true"),
            ("ProtectKernelLogs", "true"),
            ("ProtectControlGroups", "true"),
            ("ProtectClock", "true"),
            ("UMask", "0027"),
            ("ReadOnlyPaths", "/etc/azlin"),
        ] {
            assert_eq!(one(unit, key), value, "{name}: {key}");
        }
    }
}

#[test]
fn a_unit_sets_no_key_twice() {
    for unit in [DELIVER, SYNC] {
        let mut seen = std::collections::HashSet::new();
        for line in unit.lines() {
            if let Some((key, _)) = line.split_once('=') {
                assert!(seen.insert(key.to_string()), "{key} is set twice");
            }
        }
    }
}

#[test]
fn another_thread_can_write_to_the_standard_streams_while_a_run_of_the_tools_holds_them() {
    use std::io::Write;

    let (_input, _out, _err) = crate::app::standard_streams();
    for stream in ["the standard error stream", "the standard output stream"] {
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let wrote = if stream.contains("error") {
                std::io::stderr().write_all(b"").is_ok()
            } else {
                std::io::stdout().write_all(b"").is_ok()
            };
            let _ = done.send(wrote);
        });
        assert_eq!(
            wait.recv_timeout(std::time::Duration::from_secs(20)),
            Ok(true),
            "a thread that writes to {stream} waits for the run for ever: the streams of the run are locked"
        );
    }
}
