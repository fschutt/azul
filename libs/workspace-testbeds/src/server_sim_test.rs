//! The server simulator: what the app gets back from it, and that the history timer on it is
//! the real `azdrive monitor` writing a real ring file.

use std::sync::Arc;

use azdrive_cli::monitor::units;
use azul_storage::testing::TempDir;
use azworkspace_core::{
    metrics::{
        source::{Collected, Context, Source},
        source_drive::DriveSource,
        source_mail::MailSource,
        source_server::{self, Backfill, Sampler, ServerSource},
        Store,
    },
    server_orders::watch::{Asks, History, Server, Timer},
    stalwart_ssh::Reach,
};

use crate::server_sim::{Program, ServerSim};

// the start of a minute: 1_800_057_600 is 30_000_960 minutes
const NOW: u64 = 1_800_057_600;

fn backfill(sim: &ServerSim, store: &mut Store) -> Backfill {
    source_server::backfill(sim, "srv-1", store, 0, sim.now()).expect("the server answers")
}

#[test]
fn a_server_that_is_down_answers_no_call_and_no_port() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW);
    assert!(sim.reach().can_connect("203.0.113.7", 25));
    sim.set_reachable(false);
    assert_eq!(sim.timer().unwrap_err().key, "azworkspace-ssh-failed");
    assert_eq!(sim.look_drive().unwrap_err().key, "azworkspace-ssh-failed");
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
fn the_install_puts_the_unit_and_the_timer_of_the_program_on_the_server() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW);
    assert!(!sim.timer_on());
    assert_eq!(sim.set_timer(), Ok(()));
    assert!(sim.timer_on());
    let written = sim.written();
    assert_eq!(written[0], ("azlin-monitor.service".to_string(), units::SERVICE.to_string()));
    assert_eq!(written[1], ("azlin-monitor.timer".to_string(), units::TIMER.to_string()));
}

#[test]
fn the_install_says_why_it_cannot_when_the_program_is_missing_or_too_old() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW);
    for (program, key) in [(Program::Missing, "azworkspace-monitor-install-no-program"), (Program::Old, "azworkspace-monitor-install-old-program")] {
        sim.set_program(program);
        assert_eq!(sim.set_timer().unwrap_err().key, key);
    }
    assert!(!sim.timer_on());
}

#[test]
fn a_server_without_a_timer_says_so_to_the_check_and_to_the_dump() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW);
    assert_eq!((sim.timer(), sim.history(0)), (Ok(Timer::NoTimer), Ok(History::NoTimer)));
    sim.set_program(Program::Missing);
    assert_eq!((sim.timer(), sim.history(0)), (Ok(Timer::NoProgram), Ok(History::NoProgram)));
}

#[test]
fn a_program_that_is_too_old_for_the_monitor_falls_back_to_old() {
    let dir = TempDir::create();
    // the user and the timer are left from a time when the program was new
    let sim = ServerSim::new(&dir.0, NOW).with_timer();
    sim.set_program(Program::Old);
    assert_eq!((sim.timer(), sim.history(0)), (Ok(Timer::OldProgram), Ok(History::OldProgram)));
}

#[test]
fn the_timer_is_the_real_sampler_and_its_ring_file_is_read_back_by_dump_and_check() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW).with_timer();
    sim.advance_to(NOW + 10 * 60);
    let file = sim.state_dir().join("metrics.azm");
    assert!(file.exists(), "the sampler wrote its file in the folder of the test");
    assert_eq!(source_server::check(&sim, sim.now()), Ok(Sampler::Ok));
    let Ok(History::Page(page)) = sim.history(0) else { panic!("no page") };
    assert!(page.contains("AZ-MONITOR=1"));
    let mut store = Store::standard();
    let report = backfill(&sim, &mut store);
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
    assert_eq!(source_server::check(&sim, sim.now()), Ok(Sampler::Stale));
}

fn value(got: &Collected, name: &str) -> Option<f64> {
    got.samples.iter().find(|s| s.key.name == name).map(|s| s.value)
}

#[test]
fn the_look_at_the_mail_server_reads_the_queue_and_the_days_the_certificate_has_left() {
    let dir = TempDir::create();
    let sim = ServerSim::new(&dir.0, NOW);
    sim.mail(|m| m.queue = 37);
    let source = MailSource { server: "srv-1".to_string(), asks: Arc::new(sim.clone()), host: "203.0.113.7".to_string(), reach: Arc::new(sim.reach()), mail_host: "mail.example.org".to_string() };
    let got = source.collect(&Context::at(NOW));
    assert!(got.gaps.is_empty(), "{:?}", got.gaps);
    assert_eq!(value(&got, "mail.queue.length"), Some(37.0));
    let days = value(&got, "mail.cert.days");
    assert!(days.is_some_and(|d| (d - 60.0).abs() < 0.01), "{days:?}");
    // a mail server that does not say it: a gap, never a zero
    sim.mail(|m| m.says_queue = false);
    let got = source.collect(&Context::at(NOW));
    assert_eq!(value(&got, "mail.queue.length"), None);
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
    let look = || DriveSource { server: "srv-1".to_string(), asks: Arc::new(sim.clone()) }.collect(&Context::at(NOW));
    let got = look();
    assert!(got.gaps.is_empty(), "{:?}", got.gaps);
    assert_eq!(value(&got, "drive.unsynced.oldest.seconds"), Some(5400.0));
    assert_eq!(value(&got, "drive.failed.files"), Some(2.0));
    assert_eq!(value(&got, "drive.storage.down"), Some(0.0));
    assert_eq!(value(&got, "mail.delivered.count"), Some(120.0));
    assert_eq!(value(&got, "mail.failed.count"), Some(1.0));
    sim.drive(|d| d.status.unreachable_since = Some(NOW - 600));
    assert_eq!(value(&look(), "drive.storage.down"), Some(2.0));
    sim.set_program(Program::Missing);
    let got = look();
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
    let _report = backfill(&sim, &mut store);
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
    let source = ServerSource { id: "srv-1".to_string(), asks: Arc::new(sim.clone()), is: Server::Mail };
    let got = source.collect(&Context::at(sim.now()));
    let app_cpu = value(&got, "server.cpu.pct").unwrap_or(-1.0);
    let mut store = Store::standard();
    let _report = backfill(&sim, &mut store);
    let timer_cpu = store.matching("server.cpu.pct", &[]).first().and_then(|(_, s)| s.last_until(sim.now()).map(|p| p.v)).unwrap_or(-2.0);
    assert!((app_cpu - 50.0).abs() < 0.6 && (timer_cpu - 50.0).abs() < 0.6, "{app_cpu} {timer_cpu}");
}
