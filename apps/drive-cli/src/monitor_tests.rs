//! `azdrive monitor`: the arguments, the look at a machine (with the shell replaced by a fixed
//! text), the ring file it keeps, the dump the app reads, the check, the spool folder and the two
//! unit texts.

use std::{fs, path::Path, time::{Duration, UNIX_EPOCH}};

use azlin_metrics::{dump::ingest, query::{run, Query, Range}, Store};

use crate::{
    app::{route, Route},
    monitor::{self, execute, parse, spool, units, Command, Parts, Runner, FILE_NAME},
    testdir::TestDir,
    time::FixedClock,
};

const NOW: u64 = 1_800_000_000 - 1_800_000_000 % 86_400 + 86_400;

fn args(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}

/// A shell that prints the same text every time and counts how often it was asked.
struct Printed(String, std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl Runner for Printed {
    fn run(&self, script: &str) -> Result<String, String> {
        assert!(script.contains("p stat1;"), "the script of the look at the machine");
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(self.0.clone())
    }
}

struct Broken;

impl Runner for Broken {
    fn run(&self, _script: &str) -> Result<String, String> {
        Err("spawn-NotFound".to_string())
    }
}

const PRINTED: &str = "AZ-BEGIN stat1\ncpu  4705 150 1120 16250 520 0 85 0 0 0\nAZ-END stat1\n\
    AZ-BEGIN stat2\ncpu  4725 150 1130 16300 520 0 85 0 0 0\nAZ-END stat2\n\
    AZ-BEGIN loadavg\n0.42 0.30 0.21 1/312 40411\nAZ-END loadavg\n\
    AZ-BEGIN units\nstalwart.service active\nAZ-END units\n\
    AZ-BEGIN ss\nLISTEN 0 1024 0.0.0.0:25 0.0.0.0:*\nAZ-END ss\n";

fn parts(clock: &FixedClock, text: &str) -> Parts {
    Parts { clock: Box::new(clock.clone()), runner: Box::new(Printed(text.to_string(), Default::default())) }
}

fn command(line: &str) -> Command {
    parse(&args(line)).unwrap()
}

#[test]
fn monitor_is_a_route_of_the_one_program() {
    let a = args("monitor sample --mail");
    assert_eq!(route(&a), Ok(Route::Monitor(&a[1..])));
    assert_eq!(route(&args("monitor")), Ok(Route::Monitor(&[])));
}

#[test]
fn the_arguments_read_and_a_mistake_is_a_sentence() {
    let Command::Sample(flags) = command("sample --mail --unit stalwart.service --unit azlin-sync.service --state /x --spool /y") else { panic!() };
    assert!(flags.mail);
    assert_eq!(flags.units, ["stalwart.service", "azlin-sync.service"]);
    assert_eq!((flags.state.as_deref(), flags.spool.as_deref()), (Some(Path::new("/x")), Some(Path::new("/y"))));
    let Command::Dump(flags) = command("dump --since 12") else { panic!() };
    assert_eq!(flags.since, Some(12));
    assert_eq!(command("print-unit"), Command::PrintUnit);
    assert_eq!(command("print-timer"), Command::PrintTimer);
    for bad in ["", "run", "sample --unit", "sample --unit x;reboot", "sample --unit -rf", "dump --since soon", "sample --nope", "sample --unit $(id)"] {
        assert!(parse(&args(bad)).is_err(), "{bad}");
    }
    let many: String = (0..20).map(|i| format!(" --unit u{i}.service")).collect();
    assert!(parse(&args(&format!("sample{many}"))).is_err(), "the number of units is capped");
}

#[test]
fn a_look_is_one_record_and_the_dump_gives_it_back() {
    let dir = TestDir::new("look");
    let spool_dir = dir.join("spool");
    fs::create_dir_all(&spool_dir).unwrap();
    let clock = FixedClock::new(NOW);
    let state = dir.join("state");
    let flags = format!("--state {} --spool {} --mail --unit stalwart.service", state.display(), spool_dir.display());
    let sample = command(&format!("sample {flags}"));
    for minute in 0..5u64 {
        clock.set(NOW + minute * 60);
        let output = execute(&sample, &parts(&clock, PRINTED));
        assert_eq!(output.code, 0, "{}", output.stdout);
        assert!(output.stdout.contains("SAMPLES="), "{}", output.stdout);
    }
    assert!(state.join(FILE_NAME).is_file());
    let dumped = execute(&command(&format!("dump --state {}", state.display())), &parts(&clock, PRINTED));
    assert_eq!(dumped.code, 0);
    assert!(dumped.stdout.starts_with("AZ-MONITOR=1\n"));
    let mut store = Store::standard();
    let got = ingest(&mut store, &dumped.stdout, &[("server", "srv-1")], NOW + 5 * 60);
    assert_eq!(got.skipped, 0);
    let answer = run(&store, &Query::of("server.cpu.pct", Range::H1), NOW + 5 * 60);
    assert_eq!(answer.lines.len(), 1);
    assert_eq!(answer.lines[0].points.len(), 5);
    assert!(answer.lines[0].points.iter().all(|p| (p.v - 37.5).abs() < 1e-9));
    let ports = run(&store, &Query::of("mail.port.closed", Range::H1), NOW + 5 * 60);
    assert_eq!(ports.lines.len(), 4, "25, 465, 993 and 443");
    // --since gives only the newer lines
    let since = execute(&command(&format!("dump --state {} --since {}", state.display(), NOW + 3 * 60)), &parts(&clock, PRINTED));
    assert!(since.stdout.lines().count() < dumped.stdout.lines().count());
    assert!(since.stdout.contains("AZ-COUNT="));
}

#[test]
fn a_script_that_cannot_run_still_records_the_spool_and_says_so() {
    let dir = TestDir::new("broken");
    let spool_dir = dir.join("spool");
    fs::create_dir_all(&spool_dir).unwrap();
    fs::write(spool_dir.join("aa.azx"), vec![0u8; 100]).unwrap();
    let clock = FixedClock::new(NOW);
    let state = dir.join("state");
    let parts = Parts { clock: Box::new(clock.clone()), runner: Box::new(Broken) };
    let output = execute(&command(&format!("sample --state {} --spool {}", state.display(), spool_dir.display())), &parts);
    assert_eq!(output.code, 0);
    assert!(output.stdout.contains("AZ-ERROR=script-spawn-NotFound"), "{}", output.stdout);
    let checked = execute(&command(&format!("check --state {}", state.display())), &parts);
    assert_eq!(checked.code, 0, "{}", checked.stdout);
}

#[test]
fn check_says_none_ok_or_stale() {
    let dir = TestDir::new("check");
    let state = dir.join("state");
    let clock = FixedClock::new(NOW);
    let check = command(&format!("check --state {}", state.display()));
    let none = execute(&check, &parts(&clock, PRINTED));
    assert_eq!((none.code, none.stdout.contains("STATE=none")), (2, true), "{}", none.stdout);
    let sample = command(&format!("sample --state {} --spool {}", state.display(), dir.join("nothing").display()));
    let _ = execute(&sample, &parts(&clock, PRINTED));
    let ok = execute(&check, &parts(&clock, PRINTED));
    assert_eq!(ok.code, 0, "{}", ok.stdout);
    assert!(ok.stdout.contains("STATE=ok\n") && ok.stdout.contains("RING=1\n") && ok.stdout.contains(&format!("NEWEST={NOW}\n")));
    clock.advance(monitor::STALE_AFTER + 120);
    let stale = execute(&check, &parts(&clock, PRINTED));
    assert_eq!(stale.code, 2);
    assert!(stale.stdout.contains("STATE=stale\n"));
}

#[test]
fn a_ring_file_of_a_newer_version_is_left_alone_and_said() {
    let dir = TestDir::new("newer");
    let state = dir.join("state");
    fs::create_dir_all(&state).unwrap();
    let file = state.join(FILE_NAME);
    fs::write(&file, b"AZMR\x09\0\0\0later").unwrap();
    let clock = FixedClock::new(NOW);
    for line in ["sample", "dump", "check"] {
        let output = execute(&command(&format!("{line} --state {}", state.display())), &parts(&clock, PRINTED));
        assert_eq!(output.code, 2, "{line}");
        assert!(output.stdout.contains("AZ-ERROR=file-newer"), "{}", output.stdout);
    }
    assert_eq!(fs::read(&file).unwrap(), b"AZMR\x09\0\0\0later");
}

#[test]
fn the_spool_folder_gives_files_bytes_ages_and_errors() {
    let dir = TestDir::new("spool");
    let folder = dir.join("spool");
    fs::create_dir_all(&folder).unwrap();
    let old = |name: &str, bytes: usize, seconds_ago: u64| {
        let file = fs::File::create(folder.join(name)).unwrap();
        file.set_len(bytes as u64).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(NOW - seconds_ago)).unwrap();
    };
    old("a.azx", 1000, 7200);
    old("a.ack", 10, 600);
    old("b.azx", 500, 3600);
    old("c.azx", 250, 120);
    old("c.err", 10, 100);
    old("d.ack", 10, 60);
    fs::create_dir(folder.join("sub")).unwrap();
    let samples = spool::samples(&folder, NOW, &azlin_metrics::Limits::default());
    let value = |name: &str| samples.iter().find(|s| s.key.name == name).map(|s| s.value);
    assert_eq!(value("drive.spool.files"), Some(3.0));
    assert_eq!(value("drive.spool.bytes"), Some(1750.0));
    // a.azx has its ack: the oldest without one is b.azx
    assert_eq!(value("drive.unsynced.oldest.seconds"), Some(3600.0));
    assert_eq!(value("drive.failed.files"), Some(1.0));
    assert_eq!(value("drive.ack.age.seconds"), Some(60.0));
}

#[test]
fn a_spool_folder_that_cannot_be_read_gives_nothing() {
    let dir = TestDir::new("nospool");
    assert!(spool::samples(&dir.join("missing"), NOW, &azlin_metrics::Limits::default()).is_empty());
}

fn one(unit: &str, key: &str) -> String {
    let all: Vec<&str> = unit.lines().filter_map(|l| l.strip_prefix(&format!("{key}="))).collect();
    assert_eq!(all.len(), 1, "{key} is set {} times", all.len());
    all[0].to_string()
}

#[test]
fn the_unit_runs_a_command_that_parses_as_its_own_user() {
    let exec = one(units::SERVICE, "ExecStart");
    let words = args(&exec);
    assert_eq!(words[0], "/usr/local/bin/azdrive");
    let Ok(Route::Monitor(rest)) = route(&words[1..]) else { panic!("{exec}") };
    assert!(matches!(parse(rest), Ok(Command::Sample(flags)) if flags.mail && flags.units.len() == 3));
    assert_eq!(one(units::SERVICE, "User"), "azlin-monitor");
    assert_eq!(one(units::SERVICE, "Type"), "oneshot");
    assert_eq!(one(units::SERVICE, "SupplementaryGroups"), "azlin systemd-journal");
}

#[test]
fn the_unit_has_no_network_writes_only_its_folder_and_cannot_see_the_secrets() {
    let unit = units::SERVICE;
    assert_eq!(one(unit, "IPAddressDeny"), "any");
    assert_eq!(one(unit, "IPAddressAllow"), "localhost");
    assert_eq!(one(unit, "RestrictAddressFamilies"), "AF_UNIX AF_NETLINK");
    assert_eq!(one(unit, "ReadWritePaths"), "/var/lib/azlin/monitor");
    let hidden = one(unit, "InaccessiblePaths");
    for path in ["/etc/azlin/mailboxes", "/etc/azlin/rules.json", "/etc/azlin/drive.json", "/etc/azlin/drive.credentials.json", "/var/lib/azlin/state", "/var/lib/azlin/sync"] {
        assert!(hidden.split_whitespace().any(|p| p.trim_start_matches('-') == path), "{path}");
    }
    // a server without a drive yet has none of these files and no spool: a path that is not there must not stop the unit (226/NAMESPACE)
    for key in ["InaccessiblePaths", "ReadOnlyPaths"] {
        for path in one(unit, key).split_whitespace() {
            assert!(path.starts_with('-'), "{key}: {path} has no - in front");
        }
    }
    // /proc/stat and /proc/net/dev must be readable
    assert_eq!(one(unit, "ProtectProc"), "default");
    assert_eq!(one(unit, "ProcSubset"), "all");
}

#[test]
fn the_unit_carries_the_sandbox_of_the_other_two() {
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
        ("ProtectSystem", "strict"),
        ("ProtectHome", "true"),
        ("PrivateTmp", "true"),
        ("PrivateDevices", "true"),
        ("ProtectKernelTunables", "true"),
        ("ProtectKernelModules", "true"),
        ("ProtectKernelLogs", "true"),
        ("ProtectControlGroups", "true"),
        ("ProtectClock", "true"),
        ("UMask", "0077"),
    ] {
        assert_eq!(one(units::SERVICE, key), value, "{key}");
    }
}

#[test]
fn a_unit_or_timer_sets_no_key_twice() {
    for text in [units::SERVICE, units::TIMER] {
        let mut seen = std::collections::HashSet::new();
        for line in text.lines() {
            if let Some((key, _)) = line.split_once('=') {
                assert!(seen.insert(key.to_string()), "{key} is set twice");
            }
        }
    }
}

#[test]
fn the_timer_runs_a_minute_after_the_last_run_and_at_boot() {
    assert_eq!(one(units::TIMER, "OnUnitInactiveSec"), "60");
    assert_eq!(one(units::TIMER, "OnBootSec"), "30");
    assert_eq!(one(units::TIMER, "WantedBy"), "timers.target");
}

#[test]
fn print_unit_and_print_timer_print_exactly_the_texts() {
    let clock = FixedClock::new(NOW);
    assert_eq!(execute(&Command::PrintUnit, &parts(&clock, PRINTED)).stdout, units::SERVICE);
    assert_eq!(execute(&Command::PrintTimer, &parts(&clock, PRINTED)).stdout, units::TIMER);
}

#[test]
fn a_snapshot_is_written_when_old_points_are_there() {
    let dir = TestDir::new("snapshot");
    let state = dir.join("state");
    let clock = FixedClock::new(NOW);
    let sample = command(&format!("sample --state {} --spool {}", state.display(), dir.join("none").display()));
    let _ = execute(&sample, &parts(&clock, PRINTED));
    let first = fs::metadata(state.join(FILE_NAME)).unwrap().len();
    // three days later the first point is older than the raw tier: a snapshot folds it
    clock.set(NOW + 3 * 86_400);
    let output = execute(&sample, &parts(&clock, PRINTED));
    assert_eq!(output.code, 0, "{}", output.stdout);
    let dumped = execute(&command(&format!("dump --state {}", state.display())), &parts(&clock, PRINTED));
    assert!(dumped.stdout.contains("\"r\":\"m\""), "an old look is a bucket now");
    assert!(first > 0);
}
