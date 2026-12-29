//! The server simulator: what the app's scripts get back from it, and that the history timer on it is
//! the real `azdrive monitor` writing a real ring file.

use std::{path::PathBuf, time::Duration};

use azdrive_cli::monitor::units;
use azul_storage::testing::TempDir;
use azworkspace_core::{
    metrics::{
        source::{Context, Source},
        source_drive, source_mail,
        source_server::{self, Sampler, ServerSource},
        Limits, Store,
    },
    ssh::{SshTransport, Target},
    stalwart_ssh::Reach,
};

use crate::server_sim::{Program, ServerSim};

// the start of a minute: 1_800_057_600 is 30_000_960 minutes
const NOW: u64 = 1_800_057_600;

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/k"), known_hosts: PathBuf::from("/h") }
}

fn ask(sim: &ServerSim, script: &str) -> azworkspace_core::ssh::Output {
    sim.run(&target(), script, Duration::from_secs(5)).expect("the server answers")
}

#[test]
fn a_server_that_is_down_answers_no_call_and_no_port() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW);
    assert!(sim.reach().can_connect("203.0.113.7", 25));
    sim.set_reachable(false);
    assert!(sim.run(&target(), "echo hi", Duration::from_secs(5)).is_err());
    assert!(!sim.reach().can_connect("203.0.113.7", 25));
    sim.set_reachable(true);
    assert!(sim.reach().can_connect("203.0.113.7", 25));
}

#[test]
fn a_port_that_listens_on_the_loopback_only_or_is_blocked_is_closed_from_outside() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW);
    assert!(!sim.reach().can_connect("203.0.113.7", 8080), "bound to 127.0.0.1");
    sim.block_port(25);
    assert!(!sim.reach().can_connect("203.0.113.7", 25), "a firewall closes it while the service listens");
    sim.unblock_port(25);
    assert!(sim.reach().can_connect("203.0.113.7", 25));
    assert!(!sim.reach().can_connect("203.0.113.7", 9999), "nothing listens");
}

#[test]
fn a_script_it_does_not_know_is_command_not_found() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW);
    let out = ask(&sim, "rm -rf /\n");
    assert_eq!(out.code, 127);
    assert_eq!(sim.calls().len(), 1, "every script is kept");
}

#[test]
fn the_install_puts_the_unit_and_the_timer_of_the_program_on_the_server() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW);
    assert!(!sim.timer_on());
    let out = ask(&sim, &source_server::install_script());
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.contains("AZ-STATE=changed"));
    assert!(sim.timer_on());
    let written = sim.written();
    assert_eq!(written[0], ("azlin-monitor.service".to_string(), units::SERVICE.to_string()));
    assert_eq!(written[1], ("azlin-monitor.timer".to_string(), units::TIMER.to_string()));
}

#[test]
fn the_install_says_why_it_cannot_when_the_program_is_missing_or_too_old() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW);
    sim.set_program(Program::Missing);
    let out = ask(&sim, &source_server::install_script());
    assert_eq!((out.code, out.stderr.contains("program-missing")), (20, true));
    sim.set_program(Program::Old);
    let out = ask(&sim, &source_server::install_script());
    assert_eq!((out.code, out.stderr.contains("program-old")), (21, true));
    assert!(!sim.timer_on());
}

#[test]
fn a_server_without_a_timer_says_so_to_the_check_and_to_the_dump() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW);
    assert_eq!(source_server::parse_check(&ask(&sim, &source_server::check_script()).stdout), Sampler::None);
    assert!(ask(&sim, &source_server::dump_script(0)).stdout.contains("AZ-SAMPLER=none"));
    sim.set_program(Program::Missing);
    assert_eq!(source_server::parse_check(&ask(&sim, &source_server::check_script()).stdout), Sampler::Missing);
}

#[test]
fn a_program_that_is_too_old_for_the_monitor_falls_back_to_old() {
    let dir = TempDir::create();
    // the user and the timer are left from a time when the program was new
    let sim = ServerSim::new(&dir.0, NOW).with_timer();
    sim.set_program(Program::Old);
    assert!(ask(&sim, &source_server::dump_script(0)).stdout.contains("AZ-SAMPLER=old"));
    assert_eq!(source_server::parse_check(&ask(&sim, &source_server::check_script()).stdout), Sampler::Old);
}

#[test]
fn the_timer_is_the_real_sampler_and_its_ring_file_is_read_back_by_dump_and_check() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW).with_timer();
    sim.advance_to(NOW + 10 * 60);
    let file = sim.state_dir().join("metrics.azm");
    assert!(file.exists(), "the sampler wrote its file in the folder of the test");
    let check = ask(&sim, &source_server::check_script());
    assert_eq!(source_server::parse_check(&check.stdout), Sampler::Ok, "{}", check.stdout);
    let dump = ask(&sim, &source_server::dump_script(0));
    assert!(dump.stdout.contains("AZ-MONITOR=1"));
    let mut store = Store::standard();
    let report = source_server::backfill(&sim, &target(), "srv-1", &mut store, 0, sim.now()).expect("backfill");
    assert!(report.lines > 10 * 10, "ten looks of a dozen numbers: {report:?}");
    assert!(store.matching("server.cpu.pct", &[]).iter().any(|(k, _)| k.label("server") == Some("srv-1")));
    assert!(report.newest >= NOW + 9 * 60);
}

#[test]
fn a_timer_that_stopped_is_stale_and_the_check_says_so() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW).with_timer();
    sim.advance_to(NOW + 5 * 60);
    // the timer stops: time passes with no sample
    sim.machine(|m| m.advance(30 * 60));
    assert_eq!(source_server::parse_check(&ask(&sim, &source_server::check_script()).stdout), Sampler::Stale);
}

#[test]
fn the_look_at_the_mail_server_reads_the_queue_and_the_days_the_certificate_has_left() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW);
    sim.mail(|m| m.queue = 37);
    let script = source_mail::script("mail.example.org").expect("a host name");
    let got = source_mail::parse(&ask(&sim, &script).stdout, "srv-1", &Limits::default());
    assert!(got.gaps.is_empty(), "{:?}", got.gaps);
    let queue = got.samples.iter().find(|s| s.key.name == "mail.queue.length").map(|s| s.value);
    let days = got.samples.iter().find(|s| s.key.name == "mail.cert.days").map(|s| s.value);
    assert_eq!(queue, Some(37.0));
    assert!(days.is_some_and(|d| (d - 60.0).abs() < 0.01), "{days:?}");
    // a Stalwart whose tool does not know the object: a gap, never a zero
    sim.mail(|m| m.cli_knows_queue = false);
    let got = source_mail::parse(&ask(&sim, &script).stdout, "srv-1", &Limits::default());
    assert!(got.samples.iter().all(|s| s.key.name != "mail.queue.length"));
    assert!(got.gaps.iter().any(|g| g.what == "queue"));
}

#[test]
fn the_look_at_the_mail_to_the_drive_reads_the_status_the_sync_side_wrote() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW);
    sim.drive(|d| {
        d.status.oldest_pending_age = Some(5400);
        d.status.failed_files = 2;
        d.verified = 120;
        d.failed = 1;
    });
    let got = source_drive::parse(&ask(&sim, &source_drive::script()).stdout, "srv-1", &Limits::default());
    assert!(got.gaps.is_empty(), "{:?}", got.gaps);
    let get = |name: &str| got.samples.iter().find(|s| s.key.name == name).map(|s| s.value);
    assert_eq!(get("drive.unsynced.oldest.seconds"), Some(5400.0));
    assert_eq!(get("drive.failed.files"), Some(2.0));
    assert_eq!(get("drive.storage.down"), Some(0.0));
    assert_eq!(get("mail.delivered.count"), Some(120.0));
    assert_eq!(get("mail.failed.count"), Some(1.0));
    sim.drive(|d| d.status.unreachable_since = Some(NOW - 600));
    let got = source_drive::parse(&ask(&sim, &source_drive::script()).stdout, "srv-1", &Limits::default());
    assert_eq!(got.samples.iter().find(|s| s.key.name == "drive.storage.down").map(|s| s.value), Some(2.0));
    sim.set_program(Program::Missing);
    let got = source_drive::parse(&ask(&sim, &source_drive::script()).stdout, "srv-1", &Limits::default());
    assert!(got.samples.is_empty() && !got.gaps.is_empty());
}

#[test]
fn the_sampler_counts_the_spool_folder_by_names_sizes_and_ages_only() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW).with_timer();
    sim.put_spool("a", 1000, 7200, false);
    sim.put_spool("b", 500, 60, false);
    sim.put_spool("c", 700, 9000, true);
    sim.fail_spool("d");
    sim.advance_to(NOW + 120);
    let mut store = Store::standard();
    let _ = source_server::backfill(&sim, &target(), "srv-1", &mut store, 0, sim.now()).expect("backfill");
    let latest = |name: &str| store.matching(name, &[]).first().and_then(|(_, s)| s.last_until(sim.now()).map(|p| p.v));
    assert_eq!(latest("drive.spool.files"), Some(3.0));
    assert_eq!(latest("drive.spool.bytes"), Some(2200.0));
    // the oldest file that was not read back: a is 2 hours old (and two minutes more by now), c was acked
    assert!(latest("drive.unsynced.oldest.seconds").is_some_and(|s| (7200.0..=7500.0).contains(&s)), "{:?}", latest("drive.unsynced.oldest.seconds"));
    assert_eq!(latest("drive.failed.files"), Some(1.0));
}

#[test]
fn the_look_of_the_app_and_the_timer_are_the_same_numbers_on_the_same_series() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW).with_timer();
    sim.machine(|m| m.busy = 0.5);
    sim.advance_to(NOW + 3 * 60);
    let source = ServerSource::new("srv-1", std::sync::Arc::new(sim.clone()), target(), true);
    let got = source.collect(&Context::at(sim.now()));
    let app_cpu = got.samples.iter().find(|s| s.key.name == "server.cpu.pct").map(|s| s.value).unwrap_or(-1.0);
    let mut store = Store::standard();
    let _ = source_server::backfill(&sim, &target(), "srv-1", &mut store, 0, sim.now()).expect("backfill");
    let timer_cpu = store.matching("server.cpu.pct", &[]).first().and_then(|(_, s)| s.last_until(sim.now()).map(|p| p.v)).unwrap_or(-2.0);
    assert!((app_cpu - 50.0).abs() < 0.6 && (timer_cpu - 50.0).abs() < 0.6, "{app_cpu} {timer_cpu}");
}
