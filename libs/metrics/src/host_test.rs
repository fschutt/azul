use crate::{
    host::{self, Options},
    model::{Kind, Sample},
    Limits,
};

// The text below was printed by a Debian 12 machine with one disk, two interfaces and Stalwart.

const STAT1: &str = "cpu  4705 150 1120 16250 520 0 85 0 0 0\n";
const STAT2: &str = "cpu  4725 150 1130 16300 520 0 85 0 0 0\n";

const MEMINFO: &str = "MemTotal:        2018720 kB\nMemAvailable:    1209400 kB\nSwapTotal:       1048572 kB\nSwapFree:         917500 kB\n";

const NETDEV: &str = "Inter-|   Receive                                                |  Transmit\n \
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    \
lo:  912211    8120    0    0    0     0          0         0   912211    8120    0    0    0     0       0          0\n  \
eth0: 5033917482 7341122    0    0    0     0          0         0 612340011 4120001    0    0    0     0       0          0\n \
veth1a2b: 100 1 0 0 0 0 0 0 200 2 0 0 0 0 0 0\n docker0: 1 1 0 0 0 0 0 0 1 1 0 0 0 0 0 0\n";

const DF: &str = "Filesystem     1024-blocks     Used Available Capacity Mounted on\n\
/dev/sda1         40470732 31244120   7150276      82% /\n\
/dev/sda15          126710     6140    120570       5% /boot/efi\n\
/dev/sdb          103080224 20616044  77220892      22% /var/lib/azlin data\n";

const DFI: &str = "Filesystem       Inodes  IUsed    IFree IUse% Mounted on\n\
/dev/sda1       2621440 262144  2359296   10% /\n\
/dev/sda15            0      0        0     - /boot/efi\n";

const SS: &str = "LISTEN 0      4096         0.0.0.0:22         0.0.0.0:*\n\
LISTEN 0      1024         0.0.0.0:25         0.0.0.0:*\n\
LISTEN 0      1024         0.0.0.0:465        0.0.0.0:*\n\
LISTEN 0      1024            [::]:993           [::]:*\n\
LISTEN 0      4096       127.0.0.1:8080       0.0.0.0:*\n\
LISTEN 0      4096           [::1]:5432          [::]:*\n";

fn output(ss: &str, failed: &str, units: &str) -> String {
    format!(
        "AZ-BEGIN stat1\n{STAT1}AZ-END stat1\nAZ-BEGIN stat2\n{STAT2}AZ-END stat2\n\
         AZ-BEGIN loadavg\n0.42 0.30 0.21 1/312 40411\nAZ-END loadavg\n\
         AZ-BEGIN meminfo\n{MEMINFO}AZ-END meminfo\n\
         AZ-BEGIN uptime\n864001.77 1700000.12\nAZ-END uptime\n\
         AZ-BEGIN netdev\n{NETDEV}AZ-END netdev\n\
         AZ-BEGIN df\n{DF}AZ-END df\nAZ-BEGIN dfi\n{DFI}AZ-END dfi\n\
         AZ-BEGIN reboot\n1\nAZ-END reboot\n\
         AZ-BEGIN failed\n{failed}\nAZ-END failed\n\
         AZ-BEGIN units\n{units}AZ-END units\n\
         AZ-BEGIN ss\n{ss}AZ-END ss\n\
         AZ-BEGIN journal\n3\nAZ-END journal\n"
    )
}

fn find<'a>(samples: &'a [Sample], name: &str, label: Option<(&str, &str)>) -> Option<&'a Sample> {
    samples.iter().find(|s| s.key.name == name && label.map_or(true, |(k, v)| s.key.label(k) == Some(v)))
}

#[test]
fn the_cpu_is_the_busy_share_between_two_looks() {
    // 20 user + 10 system + 50 idle ticks: 30 of 80
    let pct = host::cpu_percent(STAT1, STAT2).unwrap();
    assert!((pct - 37.5).abs() < 1e-9, "{pct}");
    assert_eq!(host::cpu_percent(STAT1, STAT1), None, "no time passed");
    assert_eq!(host::cpu_percent("nonsense", STAT2), None);
    assert_eq!(host::cpu_percent(STAT2, STAT1), None, "a counter that went back is not a load");
}

#[test]
fn iowait_counts_as_idle() {
    let first = "cpu  100 0 100 800 0 0 0 0\n";
    let second = "cpu  100 0 100 800 100 0 0 0\n";
    assert_eq!(host::cpu_percent(first, second), Some(0.0));
}

#[test]
fn the_load_average_reads() {
    assert_eq!(host::load_average("0.42 0.30 0.21 1/312 40411\n"), Some((0.42, 0.30, 0.21)));
    assert_eq!(host::load_average("garbage"), None);
    assert_eq!(host::load_average(""), None);
}

#[test]
fn the_memory_is_counted_from_what_is_available() {
    let m = host::meminfo(MEMINFO).unwrap();
    assert_eq!(m.total, 2_018_720 * 1024);
    assert_eq!(m.available, 1_209_400 * 1024);
    assert_eq!(m.swap_total, 1_048_572 * 1024);
    assert_eq!(host::meminfo("MemTotal: 1 kB\n"), None, "no MemAvailable: an old kernel is not guessed at");
}

#[test]
fn the_uptime_reads() {
    assert_eq!(host::uptime("864001.77 1700000.12\n"), Some(864_001.77));
    assert_eq!(host::uptime(""), None);
}

#[test]
fn the_interfaces_leave_out_the_loopback_and_the_containers() {
    let found = host::net_dev(NETDEV);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "eth0");
    assert_eq!(found[0].rx, 5_033_917_482);
    assert_eq!(found[0].tx, 612_340_011);
}

#[test]
fn the_disks_read_with_a_space_in_the_mount_and_df_counts_the_reserved_space_out() {
    let disks = host::df(DF);
    assert_eq!(disks.len(), 3);
    assert_eq!(disks[2].mount, "/var/lib/azlin data");
    let root = disks[0].used_percent().unwrap();
    // 31244120 / (31244120 + 7150276) = 81.4 (df rounds up to 82)
    assert!((root - 81.37).abs() < 0.05, "{root}");
    assert_eq!(disks[0].total, 40_470_732 * 1024);
}

#[test]
fn a_file_system_without_inode_counts_is_left_out() {
    let found = host::df_inodes(DFI);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, "/");
    assert!((found[0].1 - 10.0).abs() < 1e-9);
}

#[test]
fn the_listening_ports_leave_out_the_loopback() {
    assert_eq!(host::listening_ports(SS), vec![22, 25, 465, 993]);
    assert_eq!(host::listening_ports(""), Vec::<u16>::new());
}

#[test]
fn the_sections_are_found_even_when_a_name_starts_another() {
    let parts = host::sections("AZ-BEGIN df\nA\nAZ-END df\nAZ-BEGIN dfi\nB\nAZ-END dfi\n");
    assert_eq!(parts.get("df").copied(), Some("A\n"));
    assert_eq!(parts.get("dfi").copied(), Some("B\n"));
    // a part that is not closed is not a part
    assert_eq!(host::sections("AZ-BEGIN a\nx\n").len(), 0);
}

#[test]
fn a_whole_run_gives_the_samples() {
    let text = output(SS, "1", "stalwart-mail active\nnginx inactive\nunknown-thing unknown\nslow-one activating\n");
    let s = host::parse(&text, &Options { mail: true }, &Limits::default());
    let cpu = find(&s, "server.cpu.pct", None).unwrap();
    assert_eq!((cpu.kind, cpu.value), (Kind::Gauge, 37.5));
    assert_eq!(find(&s, "server.load.5m", None).unwrap().value, 0.30);
    let mem = find(&s, "server.mem.used.pct", None).unwrap().value;
    assert!((mem - 40.1).abs() < 0.1, "{mem}");
    let swap = find(&s, "server.swap.used.pct", None).unwrap().value;
    assert!((swap - 12.5).abs() < 0.1, "{swap}");
    assert_eq!(find(&s, "server.uptime.seconds", None).unwrap().value, 864_001.77);
    let rx = find(&s, "server.net.rx.bytes", Some(("iface", "eth0"))).unwrap();
    assert_eq!((rx.kind, rx.value), (Kind::Counter, 5_033_917_482.0));
    assert!(find(&s, "server.net.rx.bytes", Some(("iface", "lo"))).is_none());
    let root = find(&s, "server.disk.used.pct", Some(("mount", "/"))).unwrap().value;
    assert!((root - 81.37).abs() < 0.05);
    assert!(find(&s, "server.disk.inodes.pct", Some(("mount", "/"))).is_some());
    assert_eq!(find(&s, "server.reboot.needed", None).unwrap().value, 1.0);
    assert_eq!(find(&s, "server.units.failed", None).unwrap().value, 1.0);
    assert_eq!(find(&s, "server.journal.errors", None).unwrap().value, 3.0);
    // the units: active is fine (0), anything else is broken (2), an unknown unit is not there
    assert_eq!(find(&s, "server.unit.failed", Some(("unit", "stalwart-mail"))).unwrap().value, 0.0);
    assert_eq!(find(&s, "server.unit.failed", Some(("unit", "nginx"))).unwrap().value, 2.0);
    assert!(find(&s, "server.unit.failed", Some(("unit", "unknown-thing"))).is_none());
    assert_eq!(find(&s, "server.unit.failed", Some(("unit", "slow-one"))).unwrap().value, 1.0);
    // the mail ports: 25, 465 and 993 listen, 443 does not
    let closed = |port: &str| find(&s, "mail.port.closed", Some(("port", port))).unwrap().value;
    assert_eq!((closed("25"), closed("465"), closed("993"), closed("443")), (0.0, 0.0, 0.0, 1.0));
    assert_eq!(find(&s, "mail.port.closed", Some(("port", "25"))).unwrap().key.label("from"), Some("server"));
}

#[test]
fn a_machine_that_is_not_a_mail_server_has_no_port_samples() {
    let text = output(SS, "0", "");
    let s = host::parse(&text, &Options::default(), &Limits::default());
    assert!(find(&s, "mail.port.closed", None).is_none());
    assert!(find(&s, "server.cpu.pct", None).is_some());
}

#[test]
fn a_missing_part_gives_no_sample_and_the_others_stay() {
    let text = "AZ-BEGIN loadavg\n1.00 2.00 3.00 1/2 3\nAZ-END loadavg\nAZ-BEGIN meminfo\nbroken\nAZ-END meminfo\n";
    let s = host::parse(text, &Options::default(), &Limits::default());
    assert_eq!(s.len(), 3);
    assert!(find(&s, "server.mem.used.pct", None).is_none());
    assert!(host::parse("", &Options::default(), &Limits::default()).is_empty());
    assert!(host::parse("login: no such command\n", &Options::default(), &Limits::default()).is_empty());
}

#[test]
fn no_swap_is_no_swap_sample() {
    let text = "AZ-BEGIN meminfo\nMemTotal: 1000 kB\nMemAvailable: 500 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\nAZ-END meminfo\n";
    let s = host::parse(text, &Options::default(), &Limits::default());
    assert!(find(&s, "server.swap.used.pct", None).is_none());
    assert_eq!(find(&s, "server.mem.used.pct", None).unwrap().value, 50.0);
}

#[test]
fn only_plain_unit_names_go_into_the_script() {
    let kept = host::plain_units(&["stalwart-mail", "azlin-deliver@a.service", "x; reboot", "$(id)", "", "-rf", "ok_1"]);
    assert_eq!(kept, vec!["stalwart-mail", "azlin-deliver@a.service", "ok_1"]);
    let script = host::script(&["stalwart-mail", "x; reboot"]);
    assert!(script.contains("for u in stalwart-mail; do"));
    assert!(!script.contains("x; reboot"));
}

#[test]
fn the_script_changes_nothing_and_asks_for_no_privilege() {
    let script = host::script(&["stalwart-mail"]);
    for banned in ["sudo", "rm ", "kill", "systemctl restart", "systemctl start", "systemctl stop", "> /", ">>", "curl", "wget", "nc "] {
        assert!(!script.contains(banned), "the script holds {banned:?}");
    }
    // a unit that is not installed, or whose condition is not met, is "unknown", never "inactive"
    assert!(script.contains("LoadState") && script.contains("ConditionResult"));
    // every part is opened and closed
    for part in ["stat1", "stat2", "loadavg", "meminfo", "uptime", "netdev", "df", "dfi", "reboot", "failed", "units", "ss", "journal"] {
        assert!(script.contains(&format!("p {part};")) && script.contains(&format!("q {part}\n")), "{part}");
    }
}

#[test]
fn the_number_of_disks_is_capped() {
    let mut text = String::from("Filesystem 1024-blocks Used Available Capacity Mounted on\n");
    for i in 0..30 {
        text.push_str(&format!("/dev/x{i} 1000 500 500 50% /m{i}\n"));
    }
    assert_eq!(host::df(&text).len(), host::MOUNTS_MAX);
}

#[test]
fn an_output_of_nothing_but_markers_is_read_in_bounded_time_and_gives_no_part_that_is_not_closed() {
    let noise = "AZ-BEGIN x\n".repeat(300_000);
    let started = std::time::Instant::now();
    let parts = host::sections(&noise);
    assert!(parts.is_empty(), "no marker is closed");
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "took {:?}", started.elapsed());
    assert!(host::parse(&noise, &Options { mail: true }, &Limits::default()).is_empty());
    // closed parts still read when the noise comes after them
    let text = format!("AZ-BEGIN loadavg\n0.5 0.4 0.3 1/2 3\nAZ-END loadavg\n{noise}");
    assert_eq!(host::sections(&text).get("loadavg").map(|s| s.trim()), Some("0.5 0.4 0.3 1/2 3"));
    // and an output longer than the cap is cut, not read to its end
    let long = format!("{}AZ-BEGIN uptime\n5.0 1.0\nAZ-END uptime\n", " ".repeat(host::OUTPUT_MAX));
    assert!(host::sections(&long).is_empty());
}
