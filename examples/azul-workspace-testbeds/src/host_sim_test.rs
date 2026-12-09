//! The machine, read through the parsers of the monitor: what the simulator prints is what
//! `azlin_metrics::host` reads, and each number comes back as the state the test gave the machine.

use azworkspace_core::metrics::{
    host::{self, Options},
    Limits, Sample,
};

use crate::host_sim::{Disk, Machine, Unit};

const NOW: u64 = 1_800_057_600;
const UNITS: [&str; 3] = ["stalwart.service", "azlin-deliver.service", "azlin-sync.service"];

fn look(machine: &mut Machine) -> Vec<Sample> {
    let printed = machine.run_look(&host::script(&UNITS));
    host::parse(&printed, &Options { mail: true }, &Limits::default())
}

fn value(samples: &[Sample], name: &str, label: Option<(&str, &str)>) -> Option<f64> {
    samples.iter().find(|s| s.key.name == name && label.map_or(true, |(k, v)| s.key.label(k) == Some(v))).map(|s| s.value)
}

fn near(a: Option<f64>, b: f64, within: f64) -> bool {
    a.is_some_and(|a| (a - b).abs() <= within)
}

#[test]
fn a_quiet_server_reads_back_as_the_state_it_was_given() {
    let mut machine = Machine::server(NOW);
    let samples = look(&mut machine);
    assert!(near(value(&samples, "server.cpu.pct", None), 10.0, 0.01), "cpu {:?}", value(&samples, "server.cpu.pct", None));
    assert!(near(value(&samples, "server.load.1m", None), 0.20, 0.001));
    assert!(near(value(&samples, "server.load.15m", None), 0.30, 0.001));
    assert!(near(value(&samples, "server.mem.used.pct", None), 25.0, 0.01));
    assert!(near(value(&samples, "server.mem.avail.bytes", None), 3.0 * 1024.0 * 1024.0 * 1024.0, 1.0));
    assert!(near(value(&samples, "server.swap.used.pct", None), 0.0, 0.01));
    // the disk was made a third full: df rounds up, the parser counts exactly
    assert!(near(value(&samples, "server.disk.used.pct", Some(("mount", "/"))), 33.0, 0.01));
    assert!(near(value(&samples, "server.disk.inodes.pct", Some(("mount", "/"))), 10.0, 0.01));
    // the look took a second: the sleep line
    assert!(near(value(&samples, "server.uptime.seconds", None), 86_401.0, 0.5));
    assert!(near(value(&samples, "server.reboot.needed", None), 0.0, 0.0));
    assert!(near(value(&samples, "server.units.failed", None), 0.0, 0.0));
    assert!(near(value(&samples, "server.journal.errors", None), 0.0, 0.0));
    for unit in UNITS {
        assert!(near(value(&samples, "server.unit.failed", Some(("unit", unit))), 0.0, 0.0), "{unit}");
    }
    for port in ["25", "465", "993", "443"] {
        assert!(near(value(&samples, "mail.port.closed", Some(("port", port))), 0.0, 0.0), "port {port}");
    }
}

#[test]
fn the_loopback_is_not_an_interface_and_the_loopback_only_port_is_not_open_to_the_world() {
    let mut machine = Machine::server(NOW);
    let samples = look(&mut machine);
    assert!(value(&samples, "server.net.rx.bytes", Some(("iface", "eth0"))).is_some());
    assert!(value(&samples, "server.net.rx.bytes", Some(("iface", "lo"))).is_none());
    // 8080 is bound to 127.0.0.1, so it is not among the mail ports at all and the listing leaves it out
    let printed = machine.run_look(&host::script(&UNITS));
    let ports = host::listening_ports(host::sections(&printed).get("ss").copied().unwrap_or(""));
    assert!(ports.contains(&25) && !ports.contains(&8080), "{ports:?}");
}

#[test]
fn a_busy_processor_reads_as_busy() {
    let mut machine = Machine::server(NOW);
    machine.busy = 0.9;
    assert!(near(value(&look(&mut machine), "server.cpu.pct", None), 90.0, 0.6));
    machine.busy = 0.0;
    assert!(near(value(&look(&mut machine), "server.cpu.pct", None), 0.0, 0.01));
    machine.busy = 1.0;
    assert!(near(value(&look(&mut machine), "server.cpu.pct", None), 100.0, 0.01));
}

#[test]
fn a_full_disk_a_failed_service_and_a_closed_port_show() {
    let mut machine = Machine::server(NOW);
    machine.disks = vec![Disk::new("/dev/vda1", "/", 40, 97), Disk::new("/dev/vdb1", "/srv/mail", 100, 12)];
    machine.units.insert("stalwart.service".to_string(), Unit::Failed);
    machine.units.insert("azlin-sync.service".to_string(), Unit::Activating);
    machine.units.insert("azlin-deliver.service".to_string(), Unit::NotInstalled);
    machine.listening.remove(&25);
    machine.reboot_required = true;
    machine.journal_errors = 7;
    let samples = look(&mut machine);
    assert!(near(value(&samples, "server.disk.used.pct", Some(("mount", "/"))), 97.0, 0.01));
    assert!(near(value(&samples, "server.disk.used.pct", Some(("mount", "/srv/mail"))), 12.0, 0.01));
    assert!(near(value(&samples, "server.unit.failed", Some(("unit", "stalwart.service"))), 2.0, 0.0));
    assert!(near(value(&samples, "server.unit.failed", Some(("unit", "azlin-sync.service"))), 1.0, 0.0));
    // a unit that is not installed is not looked at: no sample, never "broken"
    assert!(value(&samples, "server.unit.failed", Some(("unit", "azlin-deliver.service"))).is_none());
    assert!(near(value(&samples, "server.units.failed", None), 1.0, 0.0));
    assert!(near(value(&samples, "mail.port.closed", Some(("port", "25"))), 1.0, 0.0));
    assert!(near(value(&samples, "mail.port.closed", Some(("port", "465"))), 0.0, 0.0));
    assert!(near(value(&samples, "server.reboot.needed", None), 1.0, 0.0));
    assert!(near(value(&samples, "server.journal.errors", None), 7.0, 0.0));
}

#[test]
fn the_counters_only_grow_and_a_restart_starts_them_again() {
    let mut machine = Machine::server(NOW);
    let first = look(&mut machine);
    machine.advance(60);
    let second = look(&mut machine);
    let rx = |s: &[Sample]| value(s, "server.net.rx.bytes", Some(("iface", "eth0"))).unwrap_or(0.0);
    // 2000 bytes a second for the 61 seconds between the two looks (the sleep of the first look is in)
    assert!(near(Some(rx(&second) - rx(&first)), 2_000.0 * 61.0, 1.0), "{} {}", rx(&first), rx(&second));
    machine.reboot();
    let third = look(&mut machine);
    assert!(rx(&third) < rx(&second), "a restart is a smaller counter, and the query reads that as a new start");
    assert!(near(value(&third, "server.uptime.seconds", None), 1.0, 0.5));
}

#[test]
fn what_the_machine_does_not_know_prints_nothing_and_the_script_is_read_by_its_lines() {
    let mut machine = Machine::server(NOW);
    assert_eq!(machine.run_look("p odd; uname -a; q odd\n"), "AZ-BEGIN odd\nAZ-END odd\n");
    assert_eq!(machine.run_look("echo not a part\n"), "");
    let before = machine.now;
    let _ = machine.run_look("sleep 5\n");
    assert_eq!(machine.now, before + 5);
}

#[test]
fn df_rounds_the_capacity_up_as_posix_asks() {
    let mut machine = Machine::server(NOW);
    machine.disks = vec![Disk { device: "/dev/x".to_string(), mount: "/data".to_string(), total_kb: 1000, used_kb: 851, inodes: 1000, inodes_used: 851 }];
    let text = machine.command("df -P -k -x tmpfs");
    assert!(text.lines().nth(1).is_some_and(|l| l.contains(" 86% /data")), "{text}");
    let inodes = machine.command("df -P -i -x tmpfs");
    assert!(inodes.lines().nth(1).is_some_and(|l| l.contains(" 86% /data")), "{inodes}");
}
