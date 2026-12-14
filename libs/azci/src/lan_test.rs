//! The machines of the network: what is announced and what is believed of it, the file of what was heard, the hint of `run`,
//! the table of `node discover`, the rounds of `node announce` and the key of a machine that was found by its name. The
//! network is a list made up in each test: no packet goes out.

use std::path::Path;

use super::*;
use crate::job::{Spec, State, Status};

fn store(name: &str) -> Store {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-lan-tests").join(format!("{name}-{}-{}", std::process::id(), now_ms()));
    fs::create_dir_all(&root).unwrap();
    Store { root }
}

fn pairs(os: &str, arch: &str, cores: &str, mem: &str, ssh: &str) -> Vec<(String, String)> {
    [("v", "1"), ("os", os), ("arch", arch), ("cores", cores), ("mem", mem), ("ssh", ssh), ("azci", "0.1.0")]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn sighting(name: &str, address: &str, pairs: Vec<(String, String)>) -> Sighting {
    Sighting { name: name.to_string(), addrs: vec![address.parse().unwrap()], pairs }
}

/// A Linux box with an sshd.
fn box_sighting(name: &str, address: &str, cores: &str) -> Sighting {
    sighting(name, address, pairs("linux", "x64", cores, "15872", "22"))
}

fn device(name: &str, address: &str, cores: &str, seen_ms: u64) -> Device {
    Device::from_sighting(&box_sighting(name, address, cores), seen_ms).unwrap()
}

struct Fake {
    rounds: Vec<Result<Vec<Sighting>, String>>,
    asked: Vec<Duration>,
}

impl Fake {
    fn new(rounds: Vec<Result<Vec<Sighting>, String>>) -> Fake {
        Fake { rounds, asked: Vec::new() }
    }
}

impl Source for Fake {
    fn listen(&mut self, wait: Duration) -> Result<Vec<Sighting>, String> {
        self.asked.push(wait);
        if self.rounds.is_empty() {
            Ok(Vec::new())
        } else {
            self.rounds.remove(0)
        }
    }
}

fn node_named(name: &str, login: &str) -> Node {
    Node { name: name.to_string(), login: login.to_string(), port: 22, key: PathBuf::from("key") }
}

fn estimate(position: usize, slots: u32, eta_min: Option<f64>) -> Estimate {
    Estimate {
        id: 9,
        state: "started",
        node: "here".to_string(),
        position,
        slots,
        eta_min,
        basis: "the median of 3 earlier passed runs of this command".to_string(),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what is announced

#[test]
fn an_announcement_survives_its_pairs_and_says_nothing_else() {
    let ours = Announcement { name: "box".to_string(), os: Os::Linux, arch: Arch::X64, cores: 8, memory_mb: 15872, ssh: 22, azci: "0.1.0".to_string() };
    let sent = ours.pairs();
    assert_eq!(Announcement::parse("box", &sent), Ok(ours.clone()));
    // the keys are these and no others: no key, no secret, no user, no path, no tool, no job, no store
    let keys: Vec<&str> = sent.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["v", "os", "arch", "cores", "mem", "ssh", "azci"]);
    // the whole text is small enough for one packet
    assert!(sent.iter().map(|(k, v)| k.len() + v.len() + 2).sum::<usize>() < 100);
    // this machine can be announced
    let here = Announcement::of_this_machine("here".to_string(), 0);
    assert_eq!(Announcement::parse("here", &here.pairs()), Ok(here));
}

#[test]
fn what_is_heard_is_checked_and_a_bad_machine_is_dropped_with_a_reason() {
    let good = pairs("linux", "x64", "8", "15872", "22");
    assert!(Announcement::parse("box", &good).is_ok());
    let with = |key: &str, value: &str| -> Vec<(String, String)> { good.iter().map(|(k, v)| (k.clone(), if k == key { value.to_string() } else { v.clone() })).collect() };
    for (pairs, why) in [
        (with("v", "2"), "format"),
        (with("os", "plan9"), "os="),
        (with("arch", "mips"), "arch="),
        (with("cores", "many"), "cores="),
        (with("cores", "100000"), "cores="),
        (with("mem", "-1"), "mem="),
        (with("ssh", "70000"), "ssh="),
        (with("azci", "0.1.0;rm"), "azci="),
        (with("azci", &"9".repeat(65)), "plain text"),
        (with("os", "lin ux"), "plain text"),
        (with("os", "lin\u{1b}ux"), "plain text"),
    ] {
        let error = Announcement::parse("box", &pairs).unwrap_err();
        assert!(error.contains(why), "{error}");
    }
    assert!(Announcement::parse("box", &good[1..]).unwrap_err().contains("no v"));
    // a name that is not a label never gets as far as a table or a login
    for name in ["Box", "bo x", "a.b", "-box", "box-", "", &"x".repeat(64), "bo\u{1b}x"] {
        assert!(Announcement::parse(name, &good).is_err(), "{name:?}");
    }
    // a key that is not known is left out, and a second value of a key does not replace the first
    let mut more = good.clone();
    more.push(("extra".to_string(), "1".to_string()));
    more.push(("os".to_string(), "macos".to_string()));
    assert_eq!(Announcement::parse("box", &more).unwrap().os, Os::Linux);
}

#[test]
fn a_node_is_linux_on_x64_or_arm64_with_an_sshd() {
    let announced = |os: &str, arch: &str, ssh: &str| Announcement::parse("m", &pairs(os, arch, "8", "8192", ssh)).unwrap().is_node();
    assert!(announced("linux", "x64", "22"));
    assert!(announced("linux", "arm64", "2222"));
    assert!(!announced("macos", "arm64", "22"));
    assert!(!announced("windows", "x64", "22"));
    assert!(!announced("linux", "x64", "0"));
}

#[test]
fn a_hostname_becomes_one_label() {
    assert_eq!(label_of("Felix-MBP.local\n").as_deref(), Some("felix-mbp"));
    assert_eq!(label_of("box").as_deref(), Some("box"));
    assert_eq!(label_of("my_box 2").as_deref(), Some("my-box-2"));
    assert_eq!(label_of(&"a".repeat(80)).unwrap().len(), 63);
    assert_eq!(label_of(""), None);
    assert_eq!(label_of("..."), None);
    assert_eq!(label_of("---"), None);
}

#[test]
fn a_device_takes_the_first_address_that_can_be_used() {
    let mut seen = box_sighting("box", "127.0.0.1", "8");
    seen.addrs = ["127.0.0.1", "224.0.0.251", "255.255.255.255", "192.168.1.20", "10.0.0.5"].iter().map(|a| a.parse().unwrap()).collect();
    assert_eq!(Device::from_sighting(&seen, 5).unwrap().address, "192.168.1.20".parse::<IpAddr>().unwrap());
    seen.addrs = ["0.0.0.0", "10.0.0.5"].iter().map(|a| a.parse().unwrap()).collect();
    assert_eq!(Device::from_sighting(&seen, 5).unwrap().address, "10.0.0.5".parse::<IpAddr>().unwrap());
    // only addresses that cannot be used, or only IPv6 (the listener asks for IPv4 only)
    seen.addrs = ["127.0.0.1", "224.0.0.251", "::1", "fe80::1"].iter().map(|a| a.parse().unwrap()).collect();
    assert!(Device::from_sighting(&seen, 5).unwrap_err().contains("no address"));
    // an address that comes after the fourth is not looked at
    seen.addrs = ["127.0.0.1", "127.0.0.2", "127.0.0.3", "127.0.0.4", "192.168.1.20"].iter().map(|a| a.parse().unwrap()).collect();
    assert!(Device::from_sighting(&seen, 5).is_err());
}

#[test]
fn the_machines_of_a_listen_are_sorted_capped_and_the_bad_ones_told() {
    let mut seen: Vec<Sighting> = (0..70).map(|n| box_sighting(&format!("m{n:02}"), &format!("192.168.1.{}", n + 10), "4")).collect();
    seen.push(sighting("broken", "192.168.1.200", pairs("linux", "x64", "x", "1", "22")));
    seen.push(box_sighting("m00", "192.168.1.99", "64"));
    let (devices, told) = devices_of(&seen, 100);
    assert_eq!(devices.len(), 64);
    assert_eq!(devices[0].name(), "m00");
    // the first of a name is kept
    assert_eq!(devices[0].announced.cores, 4);
    assert!(devices.windows(2).all(|w| w[0].name() < w[1].name()));
    assert_eq!(told.len(), 2);
    assert!(told[0].starts_with("broken: ") && told[0].contains("cores="), "{told:?}");
    assert!(told[1].contains("70 machines answered, the first 64 are kept"), "{told:?}");
}

// ---------------------------------------------------------------------------------------------------------------
// the file of what was heard

#[test]
fn what_was_heard_is_kept_in_a_file_and_read_back() {
    let store = store("cache");
    assert_eq!(load(&store, 1_000), Ok(Vec::new()));
    let devices = vec![device("box", "192.168.1.20", "8", 1_000), device("nuc", "192.168.1.21", "4", 2_000)];
    save(&store, &devices).unwrap();
    assert_eq!(load(&store, 3_000), Ok(devices.clone()));
    // written beside and renamed: nothing is left over
    let left: Vec<String> = fs::read_dir(store.root.join("lan")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, ["seen.json"]);
    // a machine heard over 15 minutes ago is not read
    let later = 2_000 + FRESH_MS;
    assert_eq!(load(&store, later).unwrap().iter().map(Device::name).collect::<Vec<_>>(), ["nuc"]);
    assert_eq!(load(&store, later + 1), Ok(Vec::new()));
}

#[test]
fn a_file_that_is_too_large_or_damaged_is_told_and_not_used() {
    let store = store("cache-bad");
    let folder = store.root.join("lan");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("seen.json"), " ".repeat(CACHE_MOST_BYTES as usize + 1)).unwrap();
    assert!(load(&store, 1).unwrap_err().contains("over 64 KiB"));
    fs::write(folder.join("seen.json"), "{not json").unwrap();
    assert!(load(&store, 1).is_err());
    fs::write(folder.join("seen.json"), "{\"v\":1}").unwrap();
    assert!(load(&store, 1).unwrap_err().contains("no list of devices"));
    // an entry with a bad value is left out, the others stay
    let good = device("box", "192.168.1.20", "8", 10).to_json();
    let mut bad = good.clone();
    bad["txt"]["cores"] = json!("lots");
    fs::write(folder.join("seen.json"), serde_json::to_string(&json!({ "v": 1, "devices": [bad, good] })).unwrap()).unwrap();
    assert_eq!(load(&store, 11).unwrap().len(), 1);
}

#[test]
fn a_machine_heard_again_replaces_the_old_one_and_one_not_heard_stays_for_15_minutes() {
    let old = vec![device("box", "192.168.1.20", "4", 1_000), device("gone", "192.168.1.30", "4", 1_000), device("nuc", "192.168.1.21", "4", 600_000)];
    let now = vec![device("box", "192.168.1.22", "8", 1_000_000)];
    let merged = merge(old, now, 1_000_000);
    let names: Vec<&str> = merged.iter().map(Device::name).collect();
    // `gone` was heard over 15 minutes before
    assert_eq!(names, ["box", "nuc"]);
    assert_eq!(merged[0].address, "192.168.1.22".parse::<IpAddr>().unwrap());
    assert_eq!(merged[0].announced.cores, 8);
    // never more than the cap
    let many: Vec<Device> = (0..80).map(|n| device(&format!("m{n:02}"), "192.168.1.9", "4", 500 + n)).collect();
    assert_eq!(merge(many, Vec::new(), 600).len(), MOST_DEVICES);
}

#[test]
fn a_listen_brings_the_file_up_to_date() {
    let store = store("listen");
    let mut source = Fake::new(vec![Ok(vec![box_sighting("box", "192.168.1.20", "8")]), Ok(vec![box_sighting("nuc", "192.168.1.21", "4")])]);
    let (first, told) = listen_once(&store, &mut source, Duration::from_secs(3), 10_000).unwrap();
    assert_eq!((first.len(), told.len()), (1, 0));
    // the second listen does not hear `box` again, and the file still has it
    listen_once(&store, &mut source, Duration::from_secs(3), 20_000).unwrap();
    let kept: Vec<String> = load(&store, 20_000).unwrap().iter().map(|d| d.name().to_string()).collect();
    assert_eq!(kept, ["box", "nuc"]);
    assert_eq!(source.asked, [Duration::from_secs(3), Duration::from_secs(3)]);
    // a source that fails is an error, and the file is left as it was
    let mut broken = Fake::new(vec![Err("multicast DNS is not available here".to_string())]);
    assert!(listen_once(&store, &mut broken, Duration::from_secs(3), 30_000).unwrap_err().contains("not available"));
    assert_eq!(load(&store, 30_000).unwrap().len(), 2);
}

// ---------------------------------------------------------------------------------------------------------------
// off

#[test]
fn the_variable_and_the_file_turn_the_lan_off() {
    let store = store("off");
    assert!(enabled(&store, None));
    for off in ["off", "0", "false"] {
        assert!(!enabled(&store, Some(off)), "{off}");
    }
    fs::write(store.root.join("ci.toml"), "[lan]\noff = true\n").unwrap();
    assert!(!enabled(&store, None));
    assert!(!enabled(&store, Some("")));
    // the variable is the stronger
    assert!(enabled(&store, Some("on")));
    fs::write(store.root.join("ci.toml"), "[lan]\noff = false\n").unwrap();
    assert!(enabled(&store, None));
    fs::write(store.root.join("ci.toml"), "this is = not [toml").unwrap();
    assert!(enabled(&store, None));
}

// ---------------------------------------------------------------------------------------------------------------
// the hint

#[test]
fn the_hint_uses_the_rule_of_the_cloud_overflow() {
    // the same function: over 60 seconds and over twice as long
    assert!(!plan::spills(60, 10));
    assert!(plan::spills(61, 10));
    assert!(!plan::spills(120, 60));
    assert!(plan::spills(121, 60));
    assert!(!plan::spills(1000, 500));
    let devices = vec![device("box", "192.168.1.20", "8", 1)];
    // 120 s of work, nobody ahead: it starts at once
    assert!(suggest(&devices, &[], 120, 120).is_none());
    // one round in front of it: twice as long is not more than twice
    assert!(suggest(&devices, &[], 120, 240).is_none());
    // two rounds in front of it
    let found = suggest(&devices, &[], 120, 360).unwrap();
    assert_eq!((found.device.name(), found.here_s, found.there_s), ("box", 360, 120));
    // a short job never gets a hint, however many are ahead of it
    assert!(suggest(&devices, &[], 5, 50).is_none());
}

#[test]
fn the_time_here_counts_the_rounds_in_front_of_the_job() {
    // a free slot: it starts at once
    assert_eq!(here_seconds(&estimate(0, 1, Some(2.0))), Some((120, 120)));
    assert_eq!(here_seconds(&estimate(1, 2, Some(2.0))), Some((120, 120)));
    // one slot, one job ahead: one round first
    assert_eq!(here_seconds(&estimate(1, 1, Some(2.0))), Some((120, 240)));
    // two slots, three ahead: the second round of the slots
    assert_eq!(here_seconds(&estimate(3, 2, Some(1.0))), Some((60, 120)));
    assert_eq!(here_seconds(&estimate(4, 1, Some(2.0))), Some((120, 600)));
    // no earlier run of the command: no number, so no hint
    assert_eq!(here_seconds(&estimate(4, 1, None)), None);
    // no slots is read as one
    assert_eq!(here_seconds(&estimate(1, 0, Some(1.0))), Some((60, 120)));
}

#[test]
fn only_a_machine_that_node_add_can_use_and_that_is_not_a_node_yet_is_suggested() {
    let mac = Device::from_sighting(&sighting("mac", "192.168.1.5", pairs("macos", "arm64", "16", "8192", "22")), 1).unwrap();
    let no_ssh = Device::from_sighting(&sighting("nossh", "192.168.1.6", pairs("linux", "x64", "32", "8192", "0")), 1).unwrap();
    let small = device("small", "192.168.1.7", "2", 1);
    let big = device("big", "192.168.1.8", "16", 1);
    let twin = device("twin", "192.168.1.9", "16", 1);
    let all = vec![mac, no_ssh, small, big.clone(), twin];
    // the most cores first, and the first name among equal ones
    assert_eq!(suggest(&all, &[], 100, 1000).unwrap().device.name(), "big");
    // `big` is a node under another name (by its address), `twin` is one by its name
    let nodes = vec![node_named("workhorse", "me@192.168.1.8"), node_named("twin", "me@elsewhere")];
    assert_eq!(suggest(&all, &nodes, 100, 1000).unwrap().device.name(), "small");
    // by the name the host of the login has
    assert_eq!(suggest(&all, &[node_named("x", "me@big"), node_named("y", "me@twin")], 100, 1000).unwrap().device.name(), "small");
    let none = vec![node_named("a", "me@small"), node_named("b", "me@big"), node_named("c", "me@twin")];
    assert!(suggest(&all, &none, 100, 1000).is_none());
}

#[test]
fn the_text_of_the_hint_is_labelled_model_output_and_joins_nothing() {
    let devices = vec![device("box", "192.168.1.20", "8", 1)];
    let ahead = estimate(4, 1, Some(2.0));
    let (run_s, here_s) = here_seconds(&ahead).unwrap();
    let text = hint_text(&suggest(&devices, &[], run_s, here_s).unwrap(), &ahead);
    assert!(text.contains("4 jobs run ahead of this one: about 10 min here, about 2 min on box (192.168.1.20, 8 cores, 16 GB)"), "{text}");
    assert!(text.contains("model output: the median of 3 earlier passed runs of this command; box is assumed idle and as fast as this machine; nothing was sent there"), "{text}");
    assert!(text.contains("azci node add <user>@box --lan --host-key SHA256:... --key <file>"), "{text}");
    assert!(text.contains("azci node discover"), "{text}");
    assert!(!text.contains("--binary"), "{text}");
    let two = estimate(2, 1, Some(10.0));
    let (run_s, here_s) = here_seconds(&two).unwrap();
    let text = hint_text(&suggest(&devices, &[], run_s, here_s).unwrap(), &two);
    assert!(text.starts_with("AzCI: 2 jobs run ahead of this one: about 30 min here, about 10 min on box"), "{text}");
    assert_eq!(duration_text(45), "45 s");
    assert_eq!(duration_text(90), "2 min");
}

#[test]
fn the_hint_of_a_job_reads_the_file_and_the_history_of_the_command() {
    let store = store("hint");
    let job = |command: &str, status: Status, ms: u64| {
        let job = store.create(&Spec { command: command.to_string(), ..Spec::default() }).unwrap();
        let mut state = State::new(status);
        if ms > 0 {
            state.started_ms = 1_000;
            state.ended_ms = 1_000 + ms;
        }
        job.write_state(&state).unwrap();
        job
    };
    for _ in 0..3 {
        job("cargo test", Status::Passed, 120_000);
    }
    for _ in 0..4 {
        job("sleep 1000", Status::Running, 0);
    }
    let new = job("cargo test", Status::Preparing, 0);
    let now = 1_000_000;
    // nothing was heard: no hint
    assert_eq!(hint_with(&store, &new, None, 1, now), None);
    save(&store, &[device("box", "192.168.1.20", "8", now - 1000)]).unwrap();
    let text = hint_with(&store, &new, None, 1, now).unwrap();
    assert!(text.contains("4 jobs run ahead of this one: about 10 min here, about 2 min on box"), "{text}");
    // turned off, by the variable
    assert_eq!(hint_with(&store, &new, Some("off"), 1, now), None);
    // a machine heard over 15 minutes ago is not suggested
    assert_eq!(hint_with(&store, &new, None, 1, now + FRESH_MS + 5000), None);
    // room for all of them here: no hint
    assert_eq!(hint_with(&store, &new, None, 8, now), None);
    // a command that never passed has no number and so no hint
    let first = job("make everything", Status::Preparing, 0);
    assert_eq!(hint_with(&store, &first, None, 1, now), None);
    // a damaged file is told, and gives no hint
    fs::write(store.root.join("lan/seen.json"), "{").unwrap();
    assert_eq!(hint_with(&store, &new, None, 1, now), None);
}

#[test]
fn the_help_gets_the_lines_of_this_feature_and_nothing_else_changes() {
    let help = help(crate::HELP);
    assert_ne!(help, crate::HELP);
    let added: Vec<&str> = help.lines().filter(|l| !crate::HELP.lines().any(|o| o == *l)).collect();
    // every added line is a command of `node` or is under a command, in the column of the others
    for line in &added {
        assert!(line.starts_with("  azci node ") || line.starts_with(&" ".repeat(37)) || line.starts_with("AZCI_LAN"), "{line:?}");
        assert!(!line.starts_with(&" ".repeat(38)), "{line:?}");
    }
    for word in ["azci node discover", "azci node announce", "--lan --host-key", "AZCI_LAN=off", "model output"] {
        assert!(help.contains(word), "{word}");
    }
    // the lines that were there are still there, in their order
    let before: Vec<&str> = crate::HELP.lines().collect();
    let kept: Vec<&str> = help.lines().filter(|l| before.contains(l)).collect();
    assert_eq!(kept, before);
    // a text without the anchors is left alone
    assert_eq!(super::help("nothing here"), "nothing here");
}

// ---------------------------------------------------------------------------------------------------------------
// `node discover`

#[test]
fn the_table_says_for_each_machine_whether_node_add_can_reach_it() {
    let mac = Device::from_sighting(&sighting("mac", "192.168.1.5", pairs("macos", "arm64", "8", "8192", "22")), 1).unwrap();
    let no_ssh = Device::from_sighting(&sighting("nossh", "192.168.1.6", pairs("linux", "x64", "4", "4096", "0")), 1).unwrap();
    let silent = device("silent", "192.168.1.7", "4", 1);
    let up = device("up", "192.168.1.8", "8", 1);
    let node = device("node", "192.168.1.9", "8", 1);
    let all = vec![mac, no_ssh, silent, up, node];
    let answers = |d: &Device| d.name() != "silent";
    let joined = vec![node_named("n1", "me@192.168.1.9")];
    let text = discover_text(&all, &answers, &joined, false, 3);
    let row = |name: &str| text.lines().find(|l| l.starts_with(name)).unwrap_or_else(|| panic!("no row of {name}: {text}")).to_string();
    assert!(text.lines().next().unwrap().starts_with("name"));
    assert!(row("mac").ends_with("no: a node is Linux on x64 or arm64"));
    assert!(row("nossh").ends_with("no: its sshd did not answer when it announced"));
    assert!(row("silent").ends_with("no: port 22 does not answer from here"));
    assert!(row("up").ends_with("yes"));
    assert!(row("node").ends_with("already a node: n1"));
    assert!(row("up").contains("linux") && row("up").contains("x64") && row("up").contains("16 GB") && row("up").contains("192.168.1.8"), "{}", row("up"));
    assert!(row("mac").contains("macos") && row("mac").contains("arm64") && row("mac").contains(" 8 GB"), "{}", row("mac"));
    let value: Value = serde_json::from_str(&discover_text(&all, &answers, &joined, true, 3)).unwrap();
    let up = value.as_array().unwrap().iter().find(|d| d["name"] == "up").unwrap();
    assert_eq!((up["node_add"].as_bool(), up["cores"].as_u64(), up["memory_mb"].as_u64(), up["address"].as_str()), (Some(true), Some(8), Some(15872), Some("192.168.1.8")));
    assert_eq!(value.as_array().unwrap().iter().filter(|d| d["node_add"] == true).count(), 1);
}

#[test]
fn an_empty_network_says_what_to_do_and_that_a_plain_login_still_works() {
    let text = discover_text(&[], &|_| false, &[], false, 3);
    assert!(text.contains("no machine answered in 3 s"), "{text}");
    assert!(text.contains("azci node announce") && text.contains("block multicast") && text.contains("azci node add <user>@<address> --key <file>"), "{text}");
    assert_eq!(discover_text(&[], &|_| false, &[], true, 3), "[]");
}

#[test]
fn a_mac_is_told_about_the_permission_local_network_and_others_are_not() {
    let mac = local_network_note(true);
    assert!(mac.contains("Local Network") && mac.contains("224.0.0.251:5353"), "{mac}");
    assert_eq!(local_network_note(false), "");
}

// ---------------------------------------------------------------------------------------------------------------
// `node announce`

#[test]
fn a_round_of_announce_says_what_is_new_once_and_keeps_the_file() {
    let store = store("announce");
    let nuc = box_sighting("nuc", "192.168.1.21", "4");
    let mut source = Fake::new(vec![
        Ok(vec![box_sighting("box", "192.168.1.20", "8"), sighting("odd", "192.168.1.30", pairs("linux", "x64", "x", "1", "22"))]),
        Ok(vec![box_sighting("box", "192.168.1.20", "8"), nuc.clone(), sighting("odd", "192.168.1.30", pairs("linux", "x64", "x", "1", "22"))]),
        Err("the socket went away".to_string()),
    ]);
    let (mut known, mut told) = (BTreeSet::new(), BTreeSet::new());
    let wait = Duration::from_secs(5);
    let first = announce_round(&store, &mut source, wait, 1_000, &mut known, &mut told).unwrap();
    assert_eq!(first.len(), 2, "{first:?}");
    assert!(first[0].starts_with("AzCI: lan: odd: ") && first[0].contains("cores="), "{first:?}");
    assert_eq!(first[1], "heard box: linux x64, 8 cores, 16 GB, 192.168.1.20, can be a node");
    // the second round says only what it did not say before
    let second = announce_round(&store, &mut source, wait, 6_000, &mut known, &mut told).unwrap();
    assert_eq!(second, ["heard nuc: linux x64, 4 cores, 16 GB, 192.168.1.21, can be a node"]);
    assert_eq!(load(&store, 6_000).unwrap().len(), 2);
    // a source that fails stops the announcement with its reason
    assert_eq!(announce_round(&store, &mut source, wait, 11_000, &mut known, &mut told), Err("the socket went away".to_string()));
}

// ---------------------------------------------------------------------------------------------------------------
// `node add --lan`

#[test]
fn a_name_is_resolved_by_listening_now_and_only_to_a_machine_that_can_be_a_node() {
    let mut source = Fake::new(vec![Ok(vec![box_sighting("box", "192.168.1.20", "8"), sighting("mac", "192.168.1.5", pairs("macos", "arm64", "8", "8192", "22"))])]);
    let wait = Duration::from_secs(3);
    let found = resolve(&mut source, "box", wait, 5).unwrap();
    assert_eq!((found.name(), found.address.to_string()), ("box", "192.168.1.20".to_string()));
    assert_eq!(source.asked, [wait]);
    // the Mac is on the network and cannot be a node
    let mut source = Fake::new(vec![Ok(vec![sighting("mac", "192.168.1.5", pairs("macos", "arm64", "8", "8192", "22"))])]);
    let error = resolve(&mut source, "mac", wait, 5).unwrap_err();
    assert!(error.contains("a node must be Linux on x64 or arm64") && error.contains("macos arm64"), "{error}");
    // nobody of that name: the old file is not looked at
    let mut source = Fake::new(vec![Ok(Vec::new())]);
    let error = resolve(&mut source, "box", wait, 5).unwrap_err();
    assert!(error.contains("no machine called \"box\" answered in 3 s") && error.contains("azci node announce"), "{error}");
    // a network that is not there is an error, not an empty answer
    let mut source = Fake::new(vec![Err("multicast DNS is not available here".to_string())]);
    assert!(resolve(&mut source, "box", wait, 5).unwrap_err().contains("not available"));
}

const SHA_A: &str = "SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8";
const SHA_B: &str = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";

#[test]
fn a_fingerprint_is_sha256_and_43_characters() {
    assert!(valid_fingerprint(SHA_A));
    for bad in ["", "SHA256:", "MD5:aa:bb", "SHA256:short", &format!("{SHA_A}="), &format!("sha256:{}", &SHA_A[7..]), &format!("SHA256:{}!", &SHA_A[7..49])] {
        assert!(!valid_fingerprint(bad), "{bad}");
    }
    assert_eq!(fingerprint_in(&format!("256 {SHA_A} 192.168.1.20 (ED25519)")), Some(SHA_A));
    assert_eq!(fingerprint_in("256 MD5:aa:bb host (ED25519)"), None);
}

#[test]
fn the_key_that_is_written_to_known_hosts_is_the_one_with_the_fingerprint() {
    let scan = "# 192.168.1.20:22 SSH-2.0-OpenSSH_9.6\n192.168.1.20 ssh-rsa AAAArsa\n192.168.1.20 ssh-ed25519 AAAAed25519\n\n";
    let fingerprint_of = |line: &str| -> Option<String> {
        Some(if line.contains("AAAAed25519") { SHA_A.to_string() } else { SHA_B.to_string() })
    };
    assert_eq!(matching_line(scan, &fingerprint_of, SHA_A), Some("192.168.1.20 ssh-ed25519 AAAAed25519"));
    assert_eq!(matching_line(scan, &fingerprint_of, SHA_B), Some("192.168.1.20 ssh-rsa AAAArsa"));
    let other = format!("SHA256:{}", "A".repeat(43));
    assert_eq!(matching_line(scan, &fingerprint_of, &other), None);
    assert_eq!(matching_line("", &fingerprint_of, SHA_A), None);

    let folder = store("known-hosts").root;
    let file = folder.join(".ssh").join("known_hosts");
    let scanned = || -> Result<String, String> { Ok(scan.to_string()) };
    seed_known_hosts(&file, &scanned, &fingerprint_of, SHA_A).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "192.168.1.20 ssh-ed25519 AAAAed25519\n");
    // a second time writes nothing more
    seed_known_hosts(&file, &scanned, &fingerprint_of, SHA_A).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap().lines().count(), 1);
    // a file that does not end in a newline gets one before the new line
    fs::write(&file, "other ssh-ed25519 AAAAother").unwrap();
    seed_known_hosts(&file, &scanned, &fingerprint_of, SHA_B).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "other ssh-ed25519 AAAAother\n192.168.1.20 ssh-rsa AAAArsa\n");
    // another machine answers: nothing is written, and the error says it is not the one that was meant
    let before = fs::read_to_string(&file).unwrap();
    let error = seed_known_hosts(&file, &scanned, &fingerprint_of, &other).unwrap_err();
    assert!(error.contains("no key with that fingerprint"), "{error}");
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    // a fingerprint that is none, and a machine that shows no key
    assert!(seed_known_hosts(&file, &scanned, &fingerprint_of, "SHA256:x").unwrap_err().contains("is not SHA256:"));
    assert!(seed_known_hosts(&file, &|| Err("ssh-keyscan got no key".to_string()), &fingerprint_of, SHA_A).is_err());
}

#[test]
fn a_name_needs_a_host_key_before_anything_is_listened_for() {
    let store = store("target");
    // no key: the error comes before any packet (this test has no network)
    let error = target("me@box", 22, true, None, &store).unwrap_err();
    assert!(error.contains("--lan needs --host-key"), "{error}");
    let error = target("me@box", 22, true, Some("SHA256:x"), &store).unwrap_err();
    assert!(error.contains("is not SHA256:"), "{error}");
    // off: nothing is listened for
    fs::write(store.root.join("ci.toml"), "[lan]\noff = true\n").unwrap();
    let error = target("me@box", 22, true, Some(SHA_A), &store).unwrap_err();
    assert!(error.contains("the LAN is off here"), "{error}");
}

#[test]
fn a_machine_announces_its_build_with_the_commit_and_a_listener_reads_it_as_a_version() {
    let ours = Announcement::of_this_machine("box".to_string(), 22);
    assert_eq!(ours.azci, crate::update::build());
    assert!(ours.azci.starts_with(env!("CARGO_PKG_VERSION")) && ours.azci.contains("+g"), "{}", ours.azci);
    let heard = Device::from_sighting(&sighting("box", "10.0.0.7", ours.pairs()), 1_000).unwrap();
    assert_eq!(heard.announced.azci, ours.azci);
}
