use super::*;
use crate::scratch::{Held, Scratch};
use std::{
    cell::RefCell,
    collections::VecDeque,
    time::{SystemTime, UNIX_EPOCH},
};

fn scratch(name: &str) -> Held<Store> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("azci-update-{name}-{}-{nanos}", std::process::id())));
    fs::create_dir_all(&root).unwrap();
    Held::new(Store { root: root.to_path_buf() }, root)
}

const HERE: &str = "0.1.0+gdef987654321";
const BOX: &str = "0.1.0+g8f21c0a77b3e";
const HOUR: u64 = 3_600_000;

fn facts(azci: &str) -> String {
    format!("cores=4\nmemory_mb=8000\nos=linux\narch=x64\ntools=\nazci={azci}\ncpu=x86-64-v3\ntarget=x86_64-unknown-linux-musl\nproto=1\n")
}

const OLD_FACTS: &str = "cores=4\nmemory_mb=8000\nos=linux\narch=x64\ntools=\n";

fn reported(azci: &str, proto: u32) -> Reported {
    Reported { azci: azci.to_string(), cpu: "x86-64-v3".to_string(), target: "x86_64-unknown-linux-musl".to_string(), proto, sha384: String::new() }
}

fn seen(azci: &str, read_ms: u64, told_ms: u64) -> Seen {
    Seen { reported: reported(azci, 1), read_ms, told_ms, sent: String::new() }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| n.to_string()).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// the build and the report

#[test]
fn the_build_is_the_version_and_twelve_characters_of_the_commit() {
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(build_of(Some("8F21C0A77B3E5d9c0e1f2a3b4c5d6e7f80910111")), format!("{version}+g8f21c0a77b3e"));
    assert_eq!(build_of(Some("  abc123\n")), format!("{version}+gabc123"));
    assert_eq!(build_of(None), format!("{version}+gunknown"));
    assert_eq!(build_of(Some("")), format!("{version}+gunknown"));
    assert_eq!(build_of(Some("not a commit")), format!("{version}+gunknown"));
}

#[test]
fn a_build_in_a_git_checkout_names_its_commit() {
    let git = std::process::Command::new("git").args(["rev-parse", "HEAD"]).current_dir(env!("CARGO_MANIFEST_DIR")).output();
    let commit = git.ok().filter(|out| out.status.success()).map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string());
    let set = std::env::var("AZCI_COMMIT").unwrap_or_default();
    if let (Some(commit), true) = (commit, set.trim().is_empty()) {
        assert!(build().ends_with(&format!("+g{}", &commit[..12])), "{} for the commit {commit}", build());
    }
}

#[test]
fn the_report_of_this_machine_has_five_keys_and_reads_back() {
    let text = facts_lines();
    let read = parse_reported(&text);
    assert_eq!(read.azci, build());
    assert_eq!(read.cpu, cpu());
    assert_eq!(read.target, target());
    assert_eq!(read.proto, PROTO);
    for key in ["azci=", "cpu=", "target=", "proto=", "sha384="] {
        assert!(text.lines().any(|l| l.starts_with(key)), "{key}");
    }
    assert_eq!(read.sha384, program_sha384());
    assert_eq!(read.sha384.len(), 96, "the program of a test run can be read");
}

#[test]
fn a_sha384_in_a_report_is_96_hex_digits_or_nothing() {
    let with = |digest: &str| parse_reported(&format!("azci=x\nsha384={digest}\n")).sha384;
    assert_eq!(with(&"AB".repeat(48)), "ab".repeat(48));
    assert_eq!(with(&format!("sha384:{}", "cd".repeat(48))), "cd".repeat(48));
    assert_eq!(with("abc"), "");
    assert_eq!(with(&"zz".repeat(48)), "");
    assert_eq!(parse_reported("azci=x\n").sha384, "");
}

#[test]
fn the_report_of_the_planner_still_reads_with_the_four_keys_and_without() {
    let with = crate::plan::parse_facts("n", &facts(BOX)).unwrap();
    let without = crate::plan::parse_facts("n", OLD_FACTS).unwrap();
    assert_eq!(with.cores, 4);
    assert_eq!(without.cores, 4);
    assert_eq!(with.memory_mb, without.memory_mb);
}

#[test]
fn a_node_of_an_older_azci_reports_nothing_and_has_protocol_0() {
    assert_eq!(parse_reported(OLD_FACTS), Reported::default());
    assert_eq!(parse_reported(&facts(BOX)), reported(BOX, 1));
}

#[test]
fn what_a_node_says_is_a_word_or_nothing() {
    let long = "x".repeat(65);
    for bad in ["a\u{1b}[31mb", "has space", long.as_str(), "semi;colon"] {
        let said = parse_reported(&format!("azci={bad}\ncpu={bad}\ntarget={bad}\nproto=1\n"));
        assert_eq!(said.azci, "", "{bad:?}");
        assert_eq!(said.cpu, "", "{bad:?}");
        assert_eq!(said.target, "", "{bad:?}");
    }
    assert_eq!(parse_reported("proto=x\n").proto, 0);
    assert_eq!(parse_reported("proto=-3\n").proto, 0);
}

#[test]
fn the_processor_of_a_report_is_the_name_of_an_elf_header() {
    assert_eq!(arch_in(&facts(BOX)), Some("x86_64"));
    assert_eq!(arch_in("arch=arm64\n"), Some("aarch64"));
    assert_eq!(arch_in("arch=?\n"), None);
    assert_eq!(arch_in("cores=1\n"), None);
}

#[test]
fn the_jobs_that_run_are_counted_from_the_table_of_status() {
    let table = " job  status          time  engine             command\n   3  running       12 s  wasmer:cranelift   cargo build\n   2  passed         4 s  wasmer:cranelift   ls\n   1  preparing      0 s  wasmer:cranelift   ls\n";
    assert_eq!(running_in(table), 2);
    assert_eq!(running_in("no jobs yet"), 0);
    assert_eq!(running_in(""), 0);
}

// ---------------------------------------------------------------------------------------------------------------
// the verdict

#[test]
fn a_node_is_current_when_its_build_is_the_one_of_this_machine() {
    assert_eq!(judge(HERE, &reported(HERE, 1), PROTO_MIN), Verdict::Current);
    assert_eq!(judge(HERE, &reported(BOX, 1), PROTO_MIN), Verdict::Differs);
    assert_eq!(judge(HERE, &Reported::default(), PROTO_MIN), Verdict::NoReport);
}

#[test]
fn a_build_without_a_commit_is_never_the_same_as_another() {
    let unknown = "0.1.0+gunknown";
    assert_eq!(judge(unknown, &reported(unknown, 1), PROTO_MIN), Verdict::Differs);
    assert_eq!(judge(HERE, &reported(unknown, 1), PROTO_MIN), Verdict::Differs);
}

#[test]
fn a_protocol_below_the_oldest_is_told_in_stronger_words() {
    assert_eq!(judge(HERE, &reported(BOX, 1), 2), Verdict::TooOld);
    assert_eq!(judge(HERE, &Reported::default(), 1), Verdict::TooOld);
    assert_eq!(judge(HERE, &reported(HERE, 2), 2), Verdict::Current);
    // the oldest this program speaks with is 0: nobody is refused
    assert_eq!(PROTO_MIN, 0);
    assert!(PROTO >= PROTO_MIN);
}

// ---------------------------------------------------------------------------------------------------------------
// the warning

#[test]
fn a_node_that_differs_is_told_once_in_the_hours_and_not_again() {
    let mut cache = Cache::new();
    cache.insert("box".to_string(), seen(BOX, 1_000, 0));
    let ignores = BTreeMap::new();
    let now = 10 * HOUR;
    let text = hint_text(&mut cache, &ignores, &names(&["box"]), HERE, now, 24, PROTO_MIN).unwrap();
    assert!(text.contains("node box runs azci 0.1.0+g8f21c0a77b3e, this machine runs 0.1.0+gdef987654321"), "{text}");
    assert!(text.contains("The builds differ."), "{text}");
    assert!(text.contains("azci node update box"), "{text}");
    assert!(text.contains("azci node ignore-version box"), "{text}");
    assert_eq!(cache["box"].told_ms, now);
    // the same day: nothing
    assert_eq!(hint_text(&mut cache, &ignores, &names(&["box"]), HERE, now + 23 * HOUR, 24, PROTO_MIN), None);
    // the next day: again
    assert!(hint_text(&mut cache, &ignores, &names(&["box"]), HERE, now + 24 * HOUR, 24, PROTO_MIN).is_some());
}

#[test]
fn a_node_that_is_current_or_never_read_or_not_added_is_not_mentioned() {
    let mut cache = Cache::new();
    cache.insert("same".to_string(), seen(HERE, 1, 0));
    cache.insert("gone".to_string(), seen(BOX, 1, 0));
    let text = hint_text(&mut cache, &BTreeMap::new(), &names(&["same", "unread"]), HERE, 5 * HOUR, 24, PROTO_MIN);
    assert_eq!(text, None);
    assert_eq!(cache["gone"].told_ms, 0);
}

#[test]
fn a_node_of_an_older_azci_is_told_to_report_nothing() {
    let mut cache = Cache::new();
    cache.insert("old".to_string(), Seen { reported: Reported::default(), read_ms: 1, ..Seen::default() });
    let text = hint_text(&mut cache, &BTreeMap::new(), &names(&["old"]), HERE, 5 * HOUR, 24, PROTO_MIN).unwrap();
    assert!(text.contains("node old does not report its version (an older azci)"), "{text}");
}

#[test]
fn a_protocol_that_is_too_old_says_the_job_will_probably_fail() {
    let mut cache = Cache::new();
    cache.insert("box".to_string(), seen(BOX, 1, 0));
    let text = hint_text(&mut cache, &BTreeMap::new(), &names(&["box"]), HERE, 5 * HOUR, 24, 2).unwrap();
    assert!(text.contains("speaks protocol 1, this machine needs 2 or newer"), "{text}");
    assert!(text.contains("will probably fail"), "{text}");
}

#[test]
fn at_most_five_nodes_are_told_and_the_rest_are_counted() {
    let all: Vec<String> = (1..=7).map(|n| format!("n{n}")).collect();
    let mut cache = Cache::new();
    for name in &all {
        cache.insert(name.clone(), seen(BOX, 1, 0));
    }
    let text = hint_text(&mut cache, &BTreeMap::new(), &all, HERE, 5 * HOUR, 24, PROTO_MIN).unwrap();
    assert_eq!(text.matches("AzCI: node").count(), 5, "{text}");
    assert!(text.ends_with("and 2 more: azci node ls"), "{text}");
    // the two that were not told are told next time
    assert_eq!(cache["n6"].told_ms, 0);
    assert_eq!(cache["n7"].told_ms, 0);
    let again = hint_text(&mut cache, &BTreeMap::new(), &all, HERE, 5 * HOUR + 1, 24, PROTO_MIN).unwrap();
    assert!(again.contains("node n6") && again.contains("node n7"), "{again}");
    assert!(!again.contains(" more: "), "{again}");
}

// ---------------------------------------------------------------------------------------------------------------
// the nodes that are left alone

#[test]
fn an_ignore_without_an_option_ends_when_a_build_changes() {
    let entry = ignore_entry(IgnoreMode::Build, BOX, HERE, 5).unwrap();
    assert!(is_ignored(Some(&entry), BOX, HERE, 10 * 365 * 24 * HOUR));
    assert!(!is_ignored(Some(&entry), "0.1.0+gaaaaaaaaaaaa", HERE, 6), "the node got another build");
    assert!(!is_ignored(Some(&entry), BOX, "0.1.0+gbbbbbbbbbbbb", 6), "this machine got another build");
    assert!(!is_ignored(None, BOX, HERE, 6));
}

#[test]
fn an_ignore_for_days_ends_after_them_whatever_the_builds() {
    let entry = ignore_entry(IgnoreMode::Days(30), BOX, HERE, 1_000).unwrap();
    assert_eq!(entry.until_ms, 1_000 + 30 * 24 * HOUR);
    assert!(is_ignored(Some(&entry), "0.1.0+gother0000000", "0.1.0+gother1111111", 1_000 + 29 * 24 * HOUR));
    assert!(!is_ignored(Some(&entry), BOX, HERE, 1_000 + 30 * 24 * HOUR));
}

#[test]
fn an_ignore_for_good_never_ends_and_clear_removes_it() {
    let entry = ignore_entry(IgnoreMode::Forever, BOX, HERE, 1).unwrap();
    assert!(is_ignored(Some(&entry), "0.1.0+gother0000000", "0.1.0+gother1111111", u64::MAX - 1));
    assert_eq!(ignore_entry(IgnoreMode::Clear, BOX, HERE, 1), None);
}

#[test]
fn an_ignored_node_is_not_told_and_the_list_says_so() {
    let mut cache = Cache::new();
    cache.insert("box".to_string(), seen(BOX, 1, 0));
    let mut ignores = BTreeMap::new();
    ignores.insert("box".to_string(), ignore_entry(IgnoreMode::Build, BOX, HERE, 1).unwrap());
    assert_eq!(hint_text(&mut cache, &ignores, &names(&["box"]), HERE, 5 * HOUR, 24, PROTO_MIN), None);
    assert_eq!(status_word(&cache, &ignores, "box", HERE, 5 * HOUR), format!("azci {BOX} (differs), ignored"));
}

#[test]
fn the_list_says_what_was_read_of_each_node() {
    let mut cache = Cache::new();
    cache.insert("same".to_string(), seen(HERE, 1, 0));
    cache.insert("diff".to_string(), seen(BOX, 1, 0));
    cache.insert("old".to_string(), Seen { reported: Reported::default(), read_ms: 1, ..Seen::default() });
    let none = BTreeMap::new();
    assert_eq!(status_word(&cache, &none, "same", HERE, 5), format!("azci {HERE}"));
    assert_eq!(status_word(&cache, &none, "diff", HERE, 5), format!("azci {BOX} (differs)"));
    assert_eq!(status_word(&cache, &none, "old", HERE, 5), "azci version not reported (an older azci)");
    assert_eq!(status_word(&cache, &none, "new", HERE, 5), "version not read");
}

#[test]
fn a_node_that_runs_the_program_that_was_sent_is_current_whatever_its_build_says() {
    let unknown = "0.1.0+gunknown";
    let mut running = seen(unknown, 1, 0);
    running.reported.sha384 = new();
    running.sent = new();
    let mut other = running.clone();
    other.sent = old();
    let mut unsent = running.clone();
    unsent.sent = String::new();
    assert_eq!(judge_seen(unknown, &running, PROTO_MIN), Verdict::Current);
    assert_eq!(judge_seen(unknown, &other, PROTO_MIN), Verdict::Differs);
    assert_eq!(judge_seen(unknown, &unsent, PROTO_MIN), Verdict::Differs);
    let mut cache = Cache::new();
    cache.insert("a".to_string(), running);
    cache.insert("b".to_string(), other);
    let none = BTreeMap::new();
    assert_eq!(status_word(&cache, &none, "a", unknown, 5), format!("azci {unknown}"));
    assert_eq!(status_word(&cache, &none, "b", unknown, 5), format!("azci {unknown} (differs)"));
    assert_eq!(hint_text(&mut cache, &none, &names(&["a"]), unknown, 5 * HOUR, 24, PROTO_MIN), None);
    assert!(hint_text(&mut cache, &none, &names(&["b"]), unknown, 5 * HOUR, 24, PROTO_MIN).is_some());
}

// ---------------------------------------------------------------------------------------------------------------
// the files

#[test]
fn what_was_read_survives_the_file_and_a_new_build_is_told_again() {
    let store = scratch("record");
    record(&store, &[("box".to_string(), facts(BOX))], 1_000);
    let mut cache = load_seen(&store).unwrap();
    assert_eq!(cache["box"], Seen { reported: reported(BOX, 1), read_ms: 1_000, told_ms: 0, sent: String::new() });
    cache.get_mut("box").unwrap().told_ms = 2_000;
    save_seen(&store, &cache).unwrap();
    // the same build read again: the telling is kept
    record(&store, &[("box".to_string(), facts(BOX))], 3_000);
    let cache = load_seen(&store).unwrap();
    assert_eq!((cache["box"].read_ms, cache["box"].told_ms), (3_000, 2_000));
    // another build: told again
    record(&store, &[("box".to_string(), facts(HERE))], 4_000);
    let cache = load_seen(&store).unwrap();
    assert_eq!((cache["box"].reported.azci.as_str(), cache["box"].told_ms), (HERE, 0));
}

#[test]
fn a_node_name_that_cannot_be_a_file_is_not_kept() {
    let store = scratch("names");
    record(&store, &[("a\tb".to_string(), facts(BOX)), ("../x".to_string(), facts(BOX)), ("ok".to_string(), facts(BOX))], 1);
    let cache = load_seen(&store).unwrap();
    assert_eq!(cache.keys().cloned().collect::<Vec<_>>(), ["ok"]);
}

#[test]
fn damaged_lines_are_skipped_and_a_file_over_the_cap_is_not_read() {
    let store = scratch("caps");
    fs::create_dir_all(folder(&store)).unwrap();
    let good = seen_line("box", &seen(BOX, 1, 2));
    fs::write(folder(&store).join("seen.tsv"), format!("{good}garbage\nbox2\tonly\tthree\n\t\t\n{good}")).unwrap();
    assert_eq!(load_seen(&store).unwrap().len(), 1);
    fs::write(folder(&store).join("seen.tsv"), "x".repeat(MOST_BYTES as usize + 1)).unwrap();
    let why = load_seen(&store).unwrap_err();
    assert!(why.contains("is over 256 KiB and is not read"), "{why}");
    // the warning says so and does not stop
    assert_eq!(hint(&store, None), None, "no nodes are added in this store");
    fs::create_dir_all(store.root.join("nodes")).unwrap();
    fs::write(store.root.join("nodes").join("box"), "login=me@box\nport=22\nkey=/k\n").unwrap();
    let said = hint(&store, None).unwrap();
    assert!(said.starts_with("AzCI: ") && said.contains("is over 256 KiB and is not read"), "{said}");
}

#[test]
fn at_most_a_thousand_nodes_are_kept_the_oldest_read_go() {
    let store = scratch("many");
    let reads: Vec<(String, String)> = (0..1_005).map(|n| (format!("n{n:04}"), facts(BOX))).collect();
    // all read at the same time: the first names go
    record(&store, &reads, 7);
    let cache = load_seen(&store).unwrap();
    assert_eq!(cache.len(), MOST_NODES);
    assert!(!cache.contains_key("n0004") && cache.contains_key("n0005") && cache.contains_key("n1004"));
}

#[test]
fn the_ignore_file_survives_and_keeps_its_three_kinds() {
    let store = scratch("ignores");
    let mut ignores = BTreeMap::new();
    ignores.insert("a".to_string(), ignore_entry(IgnoreMode::Build, BOX, HERE, 1).unwrap());
    ignores.insert("b".to_string(), ignore_entry(IgnoreMode::Days(2), BOX, HERE, 1).unwrap());
    ignores.insert("c".to_string(), ignore_entry(IgnoreMode::Forever, "", HERE, 1).unwrap());
    save_ignores(&store, &ignores).unwrap();
    assert_eq!(load_ignores(&store).unwrap(), ignores);
    assert!(!folder(&store).join("ignored.part").exists());
}

#[test]
fn the_warning_reads_the_cache_and_marks_what_it_told() {
    let store = scratch("hint");
    fs::create_dir_all(store.root.join("nodes")).unwrap();
    fs::write(store.root.join("nodes").join("box"), "login=me@box\nport=22\nkey=/k\n").unwrap();
    record(&store, &[("box".to_string(), facts(BOX))], now_ms());
    let text = hint(&store, None).unwrap();
    assert!(text.contains("node box runs azci"), "{text}");
    assert_eq!(hint(&store, None), None, "once in the hours");
    assert!(load_seen(&store).unwrap()["box"].told_ms > 0);
}

#[test]
fn the_warning_can_be_turned_off_by_variable_and_by_file() {
    let store = scratch("off");
    fs::create_dir_all(store.root.join("nodes")).unwrap();
    fs::write(store.root.join("nodes").join("box"), "login=me@box\nport=22\nkey=/k\n").unwrap();
    record(&store, &[("box".to_string(), facts(BOX))], now_ms());
    for off in ["off", "0", "false"] {
        assert_eq!(hint(&store, Some(off)), None, "{off}");
    }
    fs::write(store.root.join("ci.toml"), "[update]\nhint = false\n").unwrap();
    assert_eq!(hint(&store, None), None);
    assert!(hint(&store, Some("on")).is_some(), "the variable says on");
}

#[test]
fn the_hours_of_the_warning_come_from_the_file_and_stay_between_1_and_720() {
    let store = scratch("hours");
    assert_eq!(settings(&store, None), Settings { on: true, hours: 24 });
    for (given, kept) in [(6, 6), (0, 1), (-5, 1), (100_000, 720)] {
        fs::write(store.root.join("ci.toml"), format!("[update]\nhint_hours = {given}\n")).unwrap();
        assert_eq!(settings(&store, None).hours, kept, "{given}");
    }
    fs::write(store.root.join("ci.toml"), "this is not [toml").unwrap();
    assert_eq!(settings(&store, None), Settings { on: true, hours: 24 });
}

#[test]
fn a_failed_send_to_a_node_that_differs_names_the_update() {
    let store = scratch("failure");
    record(&store, &[("box".to_string(), facts(BOX))], 1);
    let said = after_failure(&store, "box", "node box did not start the job".to_string());
    assert!(said.starts_with("node box did not start the job\n"), "{said}");
    assert!(said.contains("azci node update box"), "{said}");
    assert_eq!(after_failure(&store, "other", "why".to_string()), "why");
    record(&store, &[("same".to_string(), facts(&build()))], 1);
    if !build().ends_with("+gunknown") {
        assert_eq!(after_failure(&store, "same", "why".to_string()), "why");
    }
}

#[test]
fn the_sha384_of_a_node_and_of_the_sent_program_survive_the_file_and_a_new_read() {
    let store = scratch("sent");
    let report = format!("{}sha384={}\n", facts(BOX), new());
    record(&store, &[("box".to_string(), report.clone())], 1_000);
    SshFleet { store: &store }.sent("box", &new());
    record(&store, &[("box".to_string(), report)], 2_000);
    let cache = load_seen(&store).unwrap();
    assert_eq!((cache["box"].reported.sha384.as_str(), cache["box"].sent.as_str()), (new().as_str(), new().as_str()));
    // the line of an earlier azci ends after told_ms
    fs::write(folder(&store).join("seen.tsv"), "old\t0.1.0\tx86-64\tx86_64-unknown-linux-gnu\t1\t5\t6\n").unwrap();
    let cache = load_seen(&store).unwrap();
    assert_eq!(cache["old"].reported.azci, "0.1.0");
    assert_eq!((cache["old"].reported.sha384.as_str(), cache["old"].sent.as_str()), ("", ""));
    // a node that was not read has no entry to keep the digest in
    SshFleet { store: &store }.sent("unread", &new());
    assert!(!load_seen(&store).unwrap().contains_key("unread"));
}

// ---------------------------------------------------------------------------------------------------------------
// the program

fn elf(machine: u16) -> Vec<u8> {
    let mut head = vec![0u8; 20];
    head[..4].copy_from_slice(b"\x7fELF");
    head[4] = 2;
    head[5] = 1;
    head[18..20].copy_from_slice(&machine.to_le_bytes());
    head
}

#[test]
fn an_elf_header_names_the_processor_of_a_program() {
    assert_eq!(elf_arch(&elf(0x3e)), Ok("x86_64"));
    assert_eq!(elf_arch(&elf(0xb7)), Ok("aarch64"));
    assert!(elf_arch(&elf(0x28)).unwrap_err().contains("only x86-64 and aarch64"));
    assert!(elf_arch(b"#!/bin/sh\necho hello there").unwrap_err().contains("no ELF header"));
    assert!(elf_arch(&elf(0x3e)[..10]).is_err());
    let mut big_endian = elf(0x3e);
    big_endian[5] = 2;
    assert!(elf_arch(&big_endian).unwrap_err().contains("64 bit little endian"));
}

fn macho(cpu: u32) -> Vec<u8> {
    let mut head = vec![0u8; 20];
    head[..4].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe]);
    head[4..8].copy_from_slice(&cpu.to_le_bytes());
    head
}

#[test]
fn a_mach_o_header_names_the_processor_of_a_program_of_a_mac() {
    assert_eq!(macho_arch(&macho(0x0100_000c)), Ok("aarch64"));
    assert_eq!(macho_arch(&macho(0x0100_0007)), Ok("x86_64"));
    assert!(macho_arch(&macho(0x12)).unwrap_err().contains("only x86-64 and arm64"));
    assert!(macho_arch(&macho(0x0100_000c)[..6]).is_err());
    assert!(macho_arch(&elf(0x3e)).unwrap_err().contains("no Mach-O header"));
    assert_eq!(system_of(&elf(0xb7)), Ok(("linux", "aarch64")));
    assert_eq!(system_of(&macho(0x0100_000c)), Ok(("macos", "aarch64")));
    assert_eq!(system_of(&macho(0x0100_0007)), Ok(("macos", "x86_64")));
    let why = system_of(b"#!/bin/sh\necho hello there").unwrap_err();
    assert!(why.contains("no ELF header") && why.contains("no Mach-O header"), "{why}");
}

#[test]
fn the_system_of_a_report_names_linux_or_a_mac() {
    assert_eq!(os_in("os=linux\n"), Some("linux"));
    assert_eq!(os_in("os=macos\n"), Some("macos"));
    assert_eq!(os_in("os=darwin\n"), Some("macos"));
    assert_eq!(os_in("os=windows\n"), None);
    assert_eq!(os_in("cores=1\n"), None);
}

#[test]
fn the_digest_of_a_program_is_the_hex_the_node_makes() {
    let store = scratch("program-digest");
    let file = store.root.join("azci-x86_64");
    fs::write(&file, elf(0x3e)).unwrap();
    let program = Program::read(&file, &|_| Ok(format!("sha384:{}", "AB".repeat(48)))).unwrap();
    assert_eq!(program.sha384, "ab".repeat(48));
    assert_eq!(hex_of(&format!("{}  azci.new\n", program.sha384)).as_deref(), Some(program.sha384.as_str()));
}

#[test]
fn a_program_of_a_mac_is_read_with_its_system() {
    let store = scratch("program-mac");
    let file = store.root.join("azci-aarch64-apple-darwin");
    let mut bytes = macho(0x0100_000c);
    bytes.extend_from_slice(b"rest of the file");
    fs::write(&file, &bytes).unwrap();
    let program = Program::read(&file, &|_| Ok("d".repeat(96))).unwrap();
    assert_eq!((program.os, program.arch), ("macos", "aarch64"));
}

#[test]
fn a_program_is_read_with_its_digest_and_a_script_is_refused() {
    let store = scratch("program");
    let file = store.root.join("azci-x86_64");
    let mut bytes = elf(0x3e);
    bytes.extend_from_slice(b"rest of the file");
    fs::write(&file, &bytes).unwrap();
    let program = Program::read(&file, &|_| Ok("d".repeat(96))).unwrap();
    assert_eq!((program.os, program.arch, program.bytes, program.sha384.len()), ("linux", "x86_64", bytes.len() as u64, 96));
    let script = store.root.join("script");
    fs::write(&script, "#!/bin/sh\nexit 0\nexit 0\n").unwrap();
    let why = Program::read(&script, &|_| Ok("d".repeat(96))).unwrap_err();
    assert!(why.contains("no ELF header"), "{why}");
    let short = store.root.join("short");
    fs::write(&short, "abc").unwrap();
    assert!(Program::read(&short, &|_| Ok(String::new())).is_err());
    assert!(Program::read(&store.root.join("missing"), &|_| Ok(String::new())).is_err());
    // the digest is asked for last: a refused file is not read through
    let asked = RefCell::new(0);
    let _ = Program::read(&script, &|_| {
        *asked.borrow_mut() += 1;
        Ok(String::new())
    });
    assert_eq!(*asked.borrow(), 0);
}

#[test]
fn the_digest_is_the_96_hex_digits_of_what_the_node_printed() {
    let hex = "0123456789abcdef".repeat(6);
    assert_eq!(hex.len(), 96);
    assert_eq!(hex_of(&format!("{hex}  /home/me/.local/bin/azci\n")), Some(hex.clone()));
    assert_eq!(hex_of(&format!("{hex} */home/me/.local/bin/azci\n")), Some(hex.clone()));
    assert_eq!(hex_of(&format!("SHA2-384(/home/me/.local/bin/azci)= {}\n", hex.to_uppercase())), Some(hex.clone()));
    assert_eq!(hex_of("sha384sum: no such file\n"), None);
    assert_eq!(hex_of(&hex[..95]), None);
}

// ---------------------------------------------------------------------------------------------------------------
// `node update`

/// A node that answers what it was told. Each queue keeps its last answer.
struct FakeFleet {
    log: RefCell<Vec<String>>,
    facts: RefCell<VecDeque<Option<String>>>,
    running: RefCell<VecDeque<Option<usize>>>,
    digests: RefCell<VecDeque<Option<String>>>,
    send: Result<String, String>,
    swap: Result<(), String>,
    restore: Result<(), String>,
    smoke: Result<(), String>,
    store_check: Result<(), String>,
    unproven: bool,
    kept: RefCell<Vec<String>>,
}

fn next<T: Clone>(queue: &RefCell<VecDeque<T>>) -> T {
    let mut queue = queue.borrow_mut();
    if queue.len() > 1 {
        queue.pop_front().unwrap()
    } else {
        queue.front().cloned().unwrap()
    }
}

fn old() -> String {
    "a".repeat(96)
}

fn new() -> String {
    "b".repeat(96)
}

/// A node on the old build that takes the new program without a complaint.
fn fleet() -> FakeFleet {
    FakeFleet {
        log: RefCell::new(Vec::new()),
        facts: RefCell::new(VecDeque::from([Some(facts(BOX)), Some(facts(HERE))])),
        running: RefCell::new(VecDeque::from([Some(0)])),
        digests: RefCell::new(VecDeque::from([Some(old()), Some(new())])),
        send: Ok(new()),
        swap: Ok(()),
        restore: Ok(()),
        smoke: Ok(()),
        store_check: Ok(()),
        unproven: false,
        kept: RefCell::new(Vec::new()),
    }
}

impl FakeFleet {
    fn said(&self) -> Vec<String> {
        self.log.borrow().clone()
    }
}

impl Fleet for FakeFleet {
    fn facts(&self, _: &str) -> Result<String, String> {
        self.log.borrow_mut().push("facts".to_string());
        next(&self.facts).ok_or_else(|| SILENT.to_string())
    }
    fn running(&self, _: &str) -> Option<usize> {
        self.log.borrow_mut().push("running".to_string());
        next(&self.running)
    }
    fn digest(&self, _: &str) -> Option<String> {
        self.log.borrow_mut().push("digest".to_string());
        next(&self.digests)
    }
    fn send(&self, _: &str, file: &Path) -> Result<String, String> {
        self.log.borrow_mut().push(format!("send {}", file.display()));
        self.send.clone()
    }
    fn swap(&self, _: &str) -> Result<(), String> {
        self.log.borrow_mut().push("swap".to_string());
        self.swap.clone()
    }
    fn restore(&self, _: &str) -> Result<(), String> {
        self.log.borrow_mut().push("restore".to_string());
        self.restore.clone()
    }
    fn discard(&self, _: &str) {
        self.log.borrow_mut().push("discard".to_string());
    }
    fn sent(&self, name: &str, sha384: &str) {
        self.kept.borrow_mut().push(format!("{name} {}", &sha384[..4]));
    }
    fn smoke(&self, _: &str) -> Result<(), String> {
        self.log.borrow_mut().push("smoke".to_string());
        self.smoke.clone()
    }
    fn unproven(&self, _: &str) -> bool {
        self.unproven
    }
    fn proven(&self, _: &str) {
        self.log.borrow_mut().push("proven".to_string());
    }
    fn store_check(&self, _: &str) -> Result<(), String> {
        self.log.borrow_mut().push("store_check".to_string());
        self.store_check.clone()
    }
}

fn programs(os: &str, arch: &str) -> Result<Program, String> {
    if (os, arch) == ("linux", "x86_64") {
        Ok(Program { file: PathBuf::from("azci-x86_64-unknown-linux-musl"), sha384: new(), bytes: 1_000, arch: "x86_64", os: "linux" })
    } else {
        Err(format!("no program for {os} {arch} here: name it with --binary <file>"))
    }
}

#[test]
fn a_program_that_never_passed_its_smoke_job_runs_it_before_it_is_called_current() {
    let there = || FakeFleet { digests: RefCell::new(VecDeque::from([Some(new())])), unproven: true, ..fleet() };
    let node = there();
    assert!(matches!(update_node(&node, "box", &programs, false), Outcome::Current(_)));
    assert_eq!(node.said(), ["facts", "running", "digest", "smoke", "proven"]);
    let node = FakeFleet { smoke: Err("no Wasmer".to_string()), ..there() };
    let outcome = update_node(&node, "box", &programs, false);
    assert!(matches!(&outcome, Outcome::Failed(why) if why == "the smoke job failed: no Wasmer; the old program is back"), "{outcome:?}");
    assert_eq!(node.said().last().unwrap(), "restore");
    let node = there();
    assert!(matches!(update_node(&node, "box", &programs, true), Outcome::Planned(_)));
    assert!(!node.said().contains(&"smoke".to_string()));
}

#[test]
fn a_node_is_updated_in_the_order_that_keeps_the_old_program_until_the_end() {
    let fleet = fleet();
    let outcome = update_node(&fleet, "box", &programs, false);
    assert_eq!(
        fleet.said(),
        ["facts", "running", "digest", "send azci-x86_64-unknown-linux-musl", "running", "store_check", "swap", "digest", "smoke", "proven", "facts"]
    );
    let Outcome::Updated(line) = &outcome else { panic!("{outcome:?}") };
    assert!(line.starts_with(&format!("{BOX} -> {HERE} (x86_64-unknown-linux-musl, x86-64-v3, sha384 checked before and after")), "{line}");
    assert!(line.contains("~/.local/bin/azci.prev"), "{line}");
    assert!(outcome.is_ok());
    assert!(outcome.text("box").starts_with("box: "));
}

#[test]
fn a_node_that_runs_a_job_is_refused_and_nothing_is_sent() {
    let fleet = fleet();
    *fleet.running.borrow_mut() = VecDeque::from([Some(2)]);
    let outcome = update_node(&fleet, "box", &programs, false);
    assert_eq!(fleet.said(), ["facts", "running"]);
    let Outcome::Refused(why) = &outcome else { panic!("{outcome:?}") };
    assert!(why.contains("2 jobs run there"), "{why}");
    assert!(why.contains("azci cancel <job> --node box"), "{why}");
    assert!(!outcome.is_ok());
    *fleet.running.borrow_mut() = VecDeque::from([Some(1)]);
    let Outcome::Refused(one) = update_node(&fleet, "box", &programs, false) else { panic!() };
    assert!(one.contains("1 job runs there"), "{one}");
}

#[test]
fn a_job_that_starts_while_the_file_is_copied_stops_the_rename() {
    let fleet = fleet();
    *fleet.running.borrow_mut() = VecDeque::from([Some(0), Some(1)]);
    let outcome = update_node(&fleet, "box", &programs, false);
    assert!(matches!(outcome, Outcome::Refused(_)), "{outcome:?}");
    assert_eq!(fleet.said(), ["facts", "running", "digest", "send azci-x86_64-unknown-linux-musl", "running", "discard"]);
}

#[test]
fn a_node_that_cannot_say_whether_a_job_runs_is_not_touched() {
    let fleet = fleet();
    *fleet.running.borrow_mut() = VecDeque::from([None]);
    assert!(matches!(update_node(&fleet, "box", &programs, false), Outcome::Failed(_)));
    assert_eq!(fleet.said(), ["facts", "running"]);
}

#[test]
fn a_dry_run_reads_and_changes_nothing() {
    let fleet = fleet();
    let outcome = update_node(&fleet, "box", &programs, true);
    assert_eq!(fleet.said(), ["facts", "running", "digest"]);
    let Outcome::Planned(lines) = &outcome else { panic!("{outcome:?}") };
    assert!(lines.iter().any(|l| l.contains("send azci-x86_64-unknown-linux-musl (1000 bytes")), "{lines:?}");
    assert!(outcome.is_ok());
    assert!(outcome.text("box").starts_with("box: dry run, nothing was changed\n    "));
}

#[test]
fn the_sha384_of_the_sent_program_is_kept_after_an_update_and_for_a_node_that_has_it() {
    let fleet = fleet();
    assert!(matches!(update_node(&fleet, "box", &programs, false), Outcome::Updated(_)));
    assert_eq!(*fleet.kept.borrow(), ["box bbbb"]);
    let fleet = self::fleet();
    *fleet.digests.borrow_mut() = VecDeque::from([Some(new())]);
    assert!(matches!(update_node(&fleet, "box", &programs, false), Outcome::Current(_)));
    assert_eq!(*fleet.kept.borrow(), ["box bbbb"]);
}

#[test]
fn nothing_is_kept_when_the_update_fails_or_is_planned() {
    let mut failing = fleet();
    failing.smoke = Err("the smoke job failed".to_string());
    assert!(matches!(update_node(&failing, "box", &programs, false), Outcome::Failed(_)));
    assert!(failing.kept.borrow().is_empty());
    let planned = fleet();
    assert!(matches!(update_node(&planned, "box", &programs, true), Outcome::Planned(_)));
    assert!(planned.kept.borrow().is_empty());
}

#[test]
fn a_node_that_has_the_file_already_is_current() {
    let fleet = fleet();
    *fleet.digests.borrow_mut() = VecDeque::from([Some(new())]);
    let outcome = update_node(&fleet, "box", &programs, false);
    assert!(matches!(outcome, Outcome::Current(_)), "{outcome:?}");
    assert_eq!(fleet.said(), ["facts", "running", "digest"]);
    assert!(outcome.is_ok());
}

#[test]
fn a_copy_with_another_digest_is_deleted_and_nothing_is_replaced() {
    let fleet = FakeFleet { send: Ok("c".repeat(96)), ..fleet() };
    let outcome = update_node(&fleet, "box", &programs, false);
    let Outcome::Failed(why) = &outcome else { panic!("{outcome:?}") };
    assert!(why.contains("nothing was replaced"), "{why}");
    assert_eq!(fleet.said().last().unwrap(), "discard");
    assert!(!fleet.said().contains(&"swap".to_string()));
}

#[test]
fn a_copy_that_fails_is_deleted() {
    let fleet = FakeFleet { send: Err("copying the program failed".to_string()), ..fleet() };
    assert!(matches!(update_node(&fleet, "box", &programs, false), Outcome::Failed(_)));
    assert_eq!(fleet.said().last().unwrap(), "discard");
}

#[test]
fn a_rename_that_fails_deletes_the_copy_and_keeps_the_old_program() {
    let fleet = FakeFleet { swap: Err("no space".to_string()), ..fleet() };
    let outcome = update_node(&fleet, "box", &programs, false);
    assert_eq!(outcome, Outcome::Failed("no space".to_string()));
    assert_eq!(fleet.said().last().unwrap(), "discard");
    assert!(!fleet.said().contains(&"restore".to_string()));
}

#[test]
fn a_smoke_job_that_fails_puts_the_old_program_back() {
    let fleet = FakeFleet { smoke: Err("the smoke job failed; its log:\nbad".to_string()), ..fleet() };
    let outcome = update_node(&fleet, "box", &programs, false);
    let Outcome::Failed(why) = &outcome else { panic!("{outcome:?}") };
    assert!(why.contains("the old program is back"), "{why}");
    assert_eq!(why.matches("the smoke job failed").count(), 1, "{why}");
    assert_eq!(fleet.said().last().unwrap(), "restore");
    assert!(!outcome.is_ok());
}

#[test]
fn a_smoke_job_and_a_restore_that_both_fail_say_both() {
    let fleet = FakeFleet { smoke: Err("boom".to_string()), restore: Err("read-only".to_string()), ..fleet() };
    let Outcome::Failed(why) = update_node(&fleet, "box", &programs, false) else { panic!() };
    assert!(why.contains("boom") && why.contains("could not be put back: read-only"), "{why}");
}

#[test]
fn a_program_there_that_is_not_the_one_sent_is_put_back() {
    let fleet = fleet();
    *fleet.digests.borrow_mut() = VecDeque::from([Some(old())]);
    let Outcome::Failed(why) = update_node(&fleet, "box", &programs, false) else { panic!() };
    assert!(why.contains("not the one that was sent") && why.contains("the old program is back"), "{why}");
    assert!(!fleet.said().contains(&"smoke".to_string()));
}

#[test]
fn a_node_whose_key_is_in_the_key_store_is_not_one_that_does_not_answer() {
    let store = scratch("key-store");
    fs::create_dir_all(store.root.join("nodes")).unwrap();
    fs::write(store.root.join("nodes/web1"), "login=root@203.0.113.12\nport=22\nkey=store:deploy-0011\n").unwrap();
    let programs = |_: &str, _: &str| -> Result<Program, String> { panic!("no program is asked for") };
    let Outcome::Failed(why) = update_node(&SshFleet { store: &store }, "web1", &programs, false) else { panic!() };
    assert!(why.contains("AzWorkspace") && !why.contains(SILENT), "{why}");
    fs::write(store.root.join("nodes/web2"), "no line of a node\n").unwrap();
    let Outcome::Failed(why) = update_node(&SshFleet { store: &store }, "web2", &programs, false) else { panic!() };
    assert!(why.contains("web2") && !why.contains(SILENT), "{why}");
}

#[test]
fn a_node_that_does_not_answer_or_names_no_processor_is_a_failure() {
    let fleet = fleet();
    *fleet.facts.borrow_mut() = VecDeque::from([None]);
    let Outcome::Failed(why) = update_node(&fleet, "box", &programs, false) else { panic!() };
    assert!(why.contains("does not answer"), "{why}");
    assert_eq!(fleet.said(), ["facts"]);
    let fleet = self::fleet();
    *fleet.facts.borrow_mut() = VecDeque::from([Some("cores=1\n".to_string())]);
    let Outcome::Failed(why) = update_node(&fleet, "box", &programs, false) else { panic!() };
    assert!(why.contains("names no system or processor"), "{why}");
}

#[test]
fn a_node_of_an_older_azci_is_updated_and_the_line_says_so() {
    let fleet = fleet();
    *fleet.facts.borrow_mut() = VecDeque::from([Some(OLD_FACTS.to_string()), Some(facts(HERE))]);
    let Outcome::Updated(line) = update_node(&fleet, "old", &programs, false) else { panic!() };
    assert!(line.starts_with(&format!("an older azci -> {HERE}")), "{line}");
}

#[test]
fn a_program_for_another_processor_is_not_sent() {
    let fleet = fleet();
    *fleet.facts.borrow_mut() = VecDeque::from([Some(facts(BOX).replace("arch=x64", "arch=arm64"))]);
    let Outcome::Failed(why) = update_node(&fleet, "pi", &programs, false) else { panic!() };
    assert!(why.contains("no program for linux aarch64"), "{why}");
    assert_eq!(fleet.said(), ["facts"]);
}

#[test]
fn a_dry_run_of_a_node_that_is_busy_says_so_and_changes_nothing() {
    let fleet = fleet();
    *fleet.running.borrow_mut() = VecDeque::from([Some(1)]);
    assert!(matches!(update_node(&fleet, "box", &programs, true), Outcome::Refused(_)));
    assert_eq!(fleet.said(), ["facts", "running"]);
}

#[test]
fn folders_that_the_new_program_refuses_keep_the_old_program_in_place_and_the_chmod_lines_are_told() {
    let lines = "/home/box/.azlin/ci: the folder has mode 0775, and other accounts can write in it, so its files may have been changed. Look through it, then run: chmod 700 /home/box/.azlin/ci\n/home/box/.local/share/azci: the folder has mode 0777, and other accounts can write in it, so its files may have been changed. Look through it, then run: chmod 700 /home/box/.local/share/azci";
    let fleet = FakeFleet { store_check: Err(lines.to_string()), ..fleet() };
    let outcome = update_node(&fleet, "box", &programs, false);
    let Outcome::Failed(why) = &outcome else { panic!("{outcome:?}") };
    println!("{why}");
    assert!(why.starts_with("the folders of the node are refused by the new program, and the old program stays in place:\n"), "{why}");
    assert!(why.contains("run: chmod 700 /home/box/.azlin/ci\n") && why.ends_with("run: chmod 700 /home/box/.local/share/azci"), "{why}");
    assert_eq!(fleet.said(), ["facts", "running", "digest", "send azci-x86_64-unknown-linux-musl", "running", "store_check", "discard"]);
}

/// Runs the script that receives a program on a node, with `home` as the folder of the user, the umask given, and `bytes` as the program.
#[cfg(unix)]
fn receive_into(home: &std::path::Path, umask: &str, bytes: &[u8]) -> String {
    use std::io::Write;
    let mut child = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("umask {umask}; {}", receive_script()))
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(bytes).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).to_string()
}

#[cfg(unix)]
#[test]
fn the_program_that_a_node_receives_has_the_mode_of_the_program_there_whatever_the_umask_of_the_shell() {
    use std::os::unix::fs::PermissionsExt;
    let mode_of = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    for (old, expected) in [(0o755, 0o755), (0o750, 0o750), (0o711, 0o711), (0o700, 0o700), (0o644, 0o755), (0o640, 0o750), (0o600, 0o700)] {
        for umask in ["077", "000", "022"] {
            let store = scratch(&format!("receive-{old:o}-{umask}"));
            let bin = store.root.join(".local/bin");
            fs::create_dir_all(&bin).unwrap();
            fs::write(bin.join("azci"), "old").unwrap();
            fs::set_permissions(bin.join("azci"), fs::Permissions::from_mode(old)).unwrap();
            let said = receive_into(&store.root, umask, b"the new program");
            assert_eq!(fs::read(bin.join("azci.new")).unwrap(), b"the new program");
            assert_eq!(mode_of(&bin.join("azci.new")), expected, "old {old:03o}, umask {umask}");
            assert_eq!(mode_of(&bin.join("azci")), old, "the program that runs is left as it is until the swap");
            assert!(said.contains("azci.new"), "the digest line names the file: {said}");
        }
    }
}

#[cfg(unix)]
#[test]
fn a_first_program_on_a_node_is_received_with_mode_0755_and_the_swap_keeps_that_mode() {
    use std::os::unix::fs::PermissionsExt;
    for umask in ["077", "000", "022"] {
        let store = scratch(&format!("receive-first-{umask}"));
        receive_into(&store.root, umask, b"the first program");
        let bin = store.root.join(".local/bin");
        assert_eq!(fs::metadata(bin.join("azci.new")).unwrap().permissions().mode() & 0o777, 0o755, "umask {umask}");
        // the swap of `node update` renames the new file over the program
        fs::rename(bin.join("azci.new"), bin.join("azci")).unwrap();
        assert_eq!(fs::metadata(bin.join("azci")).unwrap().permissions().mode() & 0o777, 0o755);
    }
}
