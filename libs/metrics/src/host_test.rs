use std::collections::BTreeMap;

use crate::{
    host::{self, Ended, Got, Machine, Paper, Question, Role, UnitName, UnitState},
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

const LOAD: &str = "0.42 0.30 0.21 1/312 40411\n";

/// A machine that answers with the texts it was given. A paper or a question without a text is not there.
#[derive(Default)]
struct Told {
    papers: BTreeMap<Paper, Got>,
    answers: BTreeMap<Question, Got>,
    waited: usize,
}

fn text(text: &str) -> Got {
    Got::Text(text.to_string())
}

fn unit(name: &str) -> UnitName {
    UnitName::new(name).unwrap()
}

impl Told {
    fn paper(mut self, paper: Paper, got: Got) -> Told {
        self.papers.insert(paper, got);
        self
    }

    fn says(mut self, question: Question, got: Got) -> Told {
        self.answers.insert(question, got);
        self
    }

    fn unit(self, name: &str, answer: &str) -> Told {
        self.says(Question::Unit(unit(name)), text(answer))
    }
}

impl Machine for Told {
    fn read(&mut self, paper: Paper) -> Got {
        // a second later the counters of the processor have moved on
        if paper == Paper::Stat && self.waited > 0 && self.papers.contains_key(&paper) {
            return text(STAT2);
        }
        self.papers.get(&paper).cloned().unwrap_or(Got::NotThere)
    }

    fn ask(&mut self, question: &Question) -> Got {
        self.answers.get(question).cloned().unwrap_or(Got::NotThere)
    }

    fn wait(&mut self) {
        self.waited += 1;
    }
}

fn whole() -> Told {
    Told::default()
        .paper(Paper::Stat, text(STAT1))
        .paper(Paper::LoadAverage, text(LOAD))
        .paper(Paper::Memory, text(MEMINFO))
        .paper(Paper::Uptime, text("864001.77 1700000.12\n"))
        .paper(Paper::Network, text(NETDEV))
        .paper(Paper::RestartNeeded, text("*** System restart required ***\n"))
        .says(Question::Disks, text(DF))
        .says(Question::Inodes, text(DFI))
        .says(Question::FailedUnits, text("nginx.service loaded failed failed A high performance web server\n"))
        .says(Question::Listening, text(SS))
        .says(Question::JournalErrors, text("one\ntwo\nthree\n"))
}

fn look(machine: &mut Told, role: Role, units: &[&str]) -> Vec<Sample> {
    let units: Vec<UnitName> = units.iter().map(|name| unit(name)).collect();
    host::look(machine, role, &units, &Limits::default())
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
fn the_number_of_disks_is_capped() {
    let mut text = String::from("Filesystem 1024-blocks Used Available Capacity Mounted on\n");
    for i in 0..30 {
        text.push_str(&format!("/dev/x{i} 1000 500 500 50% /m{i}\n"));
    }
    assert_eq!(host::df(&text).len(), host::MOUNTS_MAX);
}

#[test]
fn a_whole_look_gives_the_samples() {
    let mut machine = whole()
        .unit("stalwart.service", "LoadState=loaded\nConditionResult=yes\nActiveState=active\n")
        .unit("nginx", "LoadState=loaded\nConditionResult=yes\nActiveState=failed\n")
        .unit("unknown-thing", "LoadState=not-found\nConditionResult=no\nActiveState=inactive\n")
        .unit("slow-one", "LoadState=loaded\nConditionResult=yes\nActiveState=activating\n");
    let s = look(&mut machine, Role::Mail, &["stalwart.service", "nginx", "unknown-thing", "slow-one"]);
    assert_eq!(machine.waited, 1, "the processor is looked at twice, a second apart");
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
    assert_eq!(find(&s, "server.unit.failed", Some(("unit", "stalwart.service"))).unwrap().value, 0.0);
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
    let s = look(&mut whole(), Role::Other, &[]);
    assert!(find(&s, "mail.port.closed", None).is_none());
    assert!(find(&s, "server.cpu.pct", None).is_some());
}

#[test]
fn a_missing_part_gives_no_sample_and_the_others_stay() {
    let mut machine = Told::default().paper(Paper::LoadAverage, text("1.00 2.00 3.00 1/2 3\n")).paper(Paper::Memory, text("broken\n"));
    let s = look(&mut machine, Role::Mail, &["stalwart.service"]);
    // the three load averages, and that no update asks for a restart
    let names: Vec<&str> = s.iter().map(|s| s.key.name.as_str()).collect();
    assert_eq!(names, ["server.load.1m", "server.load.5m", "server.load.15m", "server.reboot.needed"]);
    assert_eq!(s[3].value, 0.0, "the file is not there");
}

#[test]
fn a_program_that_fails_gives_no_number_and_never_a_zero_or_a_closed_port() {
    let silent = Got::printed(String::new(), Ended::WithError);
    assert_eq!(silent, Got::NotKnown);
    let mut machine = whole()
        .paper(Paper::RestartNeeded, Got::NotKnown)
        .says(Question::FailedUnits, silent.clone())
        .says(Question::Listening, silent.clone())
        .says(Question::JournalErrors, silent.clone())
        .says(Question::Unit(unit("stalwart.service")), silent);
    let s = look(&mut machine, Role::Mail, &["stalwart.service"]);
    for name in ["server.units.failed", "mail.port.closed", "server.journal.errors", "server.reboot.needed", "server.unit.failed"] {
        assert!(find(&s, name, None).is_none(), "{name}");
    }
    // df could not read one disk, said so with its exit code, and printed the others
    assert_eq!(Got::printed(DF.to_string(), Ended::WithError), text(DF));
    // a program that ended well and printed nothing says: none
    let mut quiet = whole().says(Question::FailedUnits, Got::printed(String::new(), Ended::Well));
    assert_eq!(find(&look(&mut quiet, Role::Other, &[]), "server.units.failed", None).unwrap().value, 0.0);
}

#[test]
fn no_swap_is_no_swap_sample() {
    let mut machine = Told::default().paper(Paper::Memory, text("MemTotal: 1000 kB\nMemAvailable: 500 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n"));
    let s = look(&mut machine, Role::Other, &[]);
    assert!(find(&s, "server.swap.used.pct", None).is_none());
    assert_eq!(find(&s, "server.mem.used.pct", None).unwrap().value, 50.0);
}

#[test]
fn the_state_of_a_unit_is_read_from_the_three_properties() {
    for (answer, state) in [
        ("LoadState=loaded\nConditionResult=yes\nActiveState=active\n", UnitState::Runs),
        // systemd prints them in an order of its own
        ("ActiveState=active\nLoadState=loaded\nConditionResult=yes\n", UnitState::Runs),
        ("LoadState=loaded\nConditionResult=yes\nActiveState=reloading\n", UnitState::Changes),
        ("LoadState=loaded\nConditionResult=yes\nActiveState=inactive\n", UnitState::Stopped),
        ("LoadState=loaded\nConditionResult=no\nActiveState=inactive\n", UnitState::NotMeant),
        ("LoadState=masked\nConditionResult=no\nActiveState=inactive\n", UnitState::NotMeant),
        ("LoadState=loaded\n", UnitState::NotKnown),
        ("", UnitState::NotKnown),
        ("NotLoadState=loaded\n", UnitState::NotKnown),
    ] {
        assert_eq!(host::unit_state(answer), state, "{answer:?}");
    }
}

#[test]
fn only_a_plain_name_is_the_name_of_a_unit() {
    for good in ["stalwart-mail", "azlin-deliver@a.service", "ok_1"] {
        assert_eq!(UnitName::new(good).unwrap().as_str(), good);
    }
    for bad in ["x; reboot", "$(id)", "", "-rf", "a b", "a\nb", "a'b", "a\"b", "ä", "../x/y", &"u".repeat(65)] {
        assert!(UnitName::new(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_questions_change_nothing_and_a_name_stays_one_word() {
    let all = [Question::Disks, Question::Inodes, Question::FailedUnits, Question::Unit(unit("stalwart.service")), Question::Listening, Question::JournalErrors];
    for question in &all {
        let (program, args) = question.command();
        match program {
            "df" | "ss" | "journalctl" => {}
            "systemctl" => assert!(["list-units", "show"].contains(&args[0]), "{args:?}"),
            other => panic!("{other} is started"),
        }
    }
    let one = Question::Unit(unit("stalwart.service"));
    assert_eq!(one.command().1.last(), Some(&"stalwart.service"));
}

#[test]
fn the_number_of_units_is_capped() {
    let names: Vec<String> = (0..30).map(|i| format!("u{i}.service")).collect();
    let mut machine = Told::default();
    for name in &names {
        machine = machine.unit(name, "LoadState=loaded\nActiveState=active\n");
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let s = look(&mut machine, Role::Other, &names);
    assert_eq!(s.iter().filter(|s| s.key.name == "server.unit.failed").count(), host::UNITS_MAX);
}
