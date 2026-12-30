//! What a set-up is told, and what the look at a computer finds before the first step.

use std::collections::HashSet;

use crate::{
    checks::{worst, Level},
    limits::Limits,
    stalwart_plan::{drift_word, host_checks, missing_word, parse_probe, parse_state, ports_in_the_way, sh_quote, triple_for, valid_version, values, Release, Secret, Spec, StepState},
};

fn spec() -> Spec {
    Spec::new("Example.org", Release::default(), &Limits::default()).unwrap()
}

/// What the probe printed on a fresh Debian server.
const FRESH: &str = "KERNEL=Linux
ARCH=x86_64
OS=Debian GNU/Linux 12 (bookworm)
RAM_KB=2035000
DISK_KB=31457280
IPV4=203.0.113.7
PRIVILEGE=root
SYSTEMD=1
LISTEN=0.0.0.0:22 users:((\"sshd\",pid=612,fd=3))
LISTEN=[::]:22 users:((\"sshd\",pid=612,fd=4))
INSTALLED=
SERVICE=inactive
";

#[test]
fn only_a_release_tag_may_be_put_into_a_download_address() {
    for good in ["v1.2.4", "v2.0.1", "v10.20.30"] {
        assert!(valid_version(good), "{good}");
    }
    for bad in ["", "1.2.4", "v1.2", "v1.2.4.5", "v1.2.x", "v1.2.4;id", "v1.2.4/../x", "v1..4", "v-1.2.3", "v1.2.4 ", "vv1.2.3", "v1.2.99999"] {
        assert!(!valid_version(bad), "{bad:?}");
    }
}

#[test]
fn the_cpus_the_release_is_built_for_get_a_file_name_and_the_others_are_said() {
    assert_eq!(triple_for("x86_64").unwrap(), "x86_64-unknown-linux-musl");
    assert_eq!(triple_for("amd64").unwrap(), "x86_64-unknown-linux-musl");
    assert_eq!(triple_for("aarch64").unwrap(), "aarch64-unknown-linux-musl");
    assert_eq!(triple_for("arm64").unwrap(), "aarch64-unknown-linux-musl");
    let error = triple_for("riscv64").unwrap_err();
    assert_eq!((error.key.as_str(), error.get("cpu")), ("azworkspace-install-cpu", Some("riscv64")));
}

#[test]
fn a_secret_is_never_shown_by_its_debug_form() {
    assert_eq!(format!("{:?}", Secret::new("hunter2hunter2")), "Secret(***)");
}

#[test]
fn a_spec_names_the_mail_host_and_refuses_a_bad_domain_or_version() {
    let ok = spec();
    assert_eq!((ok.domain.as_str(), ok.mail_host.as_str()), ("example.org", "mail.example.org"));
    let limits = Limits::default();
    assert_eq!(Spec::new("not a domain", Release::default(), &limits).unwrap_err().key, "azworkspace-dns-name-invalid");
    let bad = Release { stalwart: "v1.2.4; rm -rf /".to_string() };
    assert_eq!(Spec::new("example.org", bad, &limits).unwrap_err().key, "azworkspace-install-version");
    let no_number = Release { stalwart: "latest".to_string() };
    assert_eq!(Spec::new("example.org", no_number, &limits).unwrap_err().get("version"), Some("latest"));
}

#[test]
fn a_text_is_one_word_of_shell_whatever_it_holds() {
    assert_eq!(sh_quote("plain"), "'plain'");
    assert_eq!(sh_quote("it's"), "'it'\\''s'");
    #[cfg(unix)]
    for text in ["a b", "x'; echo hacked; '", "$(id)", "`id`", "line\nbreak", "\\", "\"quoted\"", "*"] {
        let out = std::process::Command::new("sh").arg("-c").arg(format!("printf %s {}", sh_quote(text))).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), text, "{text:?}");
    }
}

#[test]
fn values_are_the_lines_of_a_key_and_each_is_cut_at_the_cap() {
    let text = "A=1\nAB=2\nA=3\nA=xxxxxxxxxx\n";
    assert_eq!(values(text, "A", 100), vec!["1", "3", "xxxxxxxxxx"]);
    assert_eq!(values(text, "A", 3), vec!["1", "3", "xxx"]);
    assert!(values(text, "C", 3).is_empty());
    assert_eq!(parse_state("VERSION=1\nAZ-STATE=unchanged\n"), StepState::Unchanged);
    assert_eq!(parse_state("nothing\n"), StepState::Changed);
    // the last line counts
    assert_eq!(parse_state("AZ-STATE=unchanged\nAZ-STATE=changed\n"), StepState::Changed);
}

#[test]
fn the_probe_of_a_fresh_server_is_read_into_a_report_without_a_blocker() {
    let report = parse_probe(FRESH, &Limits::default());
    assert_eq!(report.kernel, "Linux");
    assert_eq!(report.arch, "x86_64");
    assert_eq!(report.ram_mb, 1987);
    assert_eq!(report.disk_free_mb, 30720);
    assert_eq!(report.ipv4, "203.0.113.7");
    assert_eq!((report.privilege.as_str(), report.systemd), ("root", true));
    assert_eq!(report.listening, vec![(22, "sshd".to_string())]);
    assert_eq!(report.installed, None);
    let checks = host_checks(&report);
    assert!(worst(&checks) < Level::Fail, "{checks:#?}");
}

#[test]
fn another_mail_server_on_port_25_is_in_the_way_and_stalwart_itself_is_not() {
    let text = format!("{FRESH}LISTEN=0.0.0.0:25 users:((\"master\",pid=900,fd=13))\nLISTEN=*:587 users:((\"stalwart\",pid=5,fd=3))\n");
    let report = parse_probe(&text, &Limits::default());
    assert_eq!(ports_in_the_way(&report), vec![(25, "master".to_string())]);
    let checks = host_checks(&report);
    let taken = checks.iter().find(|c| c.id == "port-25").expect("a check for port 25");
    assert_eq!(taken.level, Level::Fail);
    assert_eq!((taken.words.get("port"), taken.words.get("program")), (Some("25"), Some("master")));
    assert!(checks.iter().all(|c| c.id != "port-587"));
}

#[test]
fn a_user_without_rights_a_small_disk_and_a_foreign_system_are_blockers() {
    let text = FRESH.replace("PRIVILEGE=root", "PRIVILEGE=none").replace("DISK_KB=31457280", "DISK_KB=512000").replace("SYSTEMD=1", "SYSTEMD=0");
    let checks = host_checks(&parse_probe(&text, &Limits::default()));
    let failing: HashSet<&str> = checks.iter().filter(|c| c.level == Level::Fail).map(|c| c.id.as_str()).collect();
    assert_eq!(failing, HashSet::from(["privilege", "systemd", "disk"]));
    let mac = host_checks(&parse_probe(&FRESH.replace("KERNEL=Linux", "KERNEL=Darwin").replace("x86_64", "arm64e"), &Limits::default()));
    assert!(mac.iter().any(|c| c.id == "system" && c.level == Level::Fail));
    assert!(mac.iter().any(|c| c.id == "cpu" && c.level == Level::Fail));
}

#[test]
fn a_probe_with_nothing_in_it_is_read_without_a_panic_and_blocks() {
    let report = parse_probe("", &Limits::default());
    assert_eq!(report.ram_mb, 0);
    assert!(worst(&host_checks(&report)) == Level::Fail);
    // noise is skipped
    let noisy = parse_probe("LISTEN=\nLISTEN=garbage\nLISTEN=:99999 x\nRAM_KB=abc\n\u{0}\u{1}\n", &Limits::default());
    assert!(noisy.listening.is_empty());
    assert_eq!(noisy.ram_mb, 0);
}

/// It only reads, so it can look at the computer that runs the test.
#[cfg(unix)]
#[test]
fn the_probe_says_something_about_this_computer() {
    let out = std::process::Command::new("sh").arg("-c").arg(crate::stalwart_plan::probe_script()).output().unwrap();
    let report = parse_probe(&String::from_utf8_lossy(&out.stdout), &Limits::default());
    assert!(!report.kernel.is_empty() && !report.arch.is_empty());
}

#[test]
fn every_code_has_its_words_and_an_unknown_one_is_shown_as_it_is() {
    let drift = |code: &str| drift_word(code);
    assert_eq!((drift("file:/etc/a").key.as_str(), drift("file:/etc/a").get("what")), ("azworkspace-drift-file", Some("/etc/a")));
    assert_eq!(drift("version:v1.2.3").key, "azworkspace-drift-version");
    assert_eq!(drift("listener:https").key, "azworkspace-drift-listener");
    assert_eq!((drift("something:new").key.as_str(), drift("something:new").get("code")), ("azworkspace-drift-other", Some("something:new")));
    assert_eq!(missing_word("port:25").key, "azworkspace-missing-port");
    assert_eq!(missing_word("user:stalwart").get("what"), Some("stalwart"));
    assert_eq!(missing_word("new-kind").key, "azworkspace-missing-other");
}
