//! The Stalwart plan: the scripts are valid shell and hold no secret of the app, the plan that
//! Stalwart is given is what the real server accepted on a runner, and the readers read what the
//! real server printed (the lines below were copied from Stalwart 1.2.3 and 1.2.4 runs).

use std::collections::HashSet;

use crate::{
    checks::{worst, Fix, Level},
    dns_records::DkimAlgorithm,
    limits::Limits,
    stalwart_plan::{
        config_plan, domain_id, domains_script, health_checks, health_script, host_checks, install_scripts, keys_of, mailbox_plan,
        mailbox_script, parse_health, parse_probe, parse_secret, parse_state, ports_in_the_way, restart_script, reveal_script, script_for, sh_quote, triple_for, undo_script,
        valid_version, values, CertificateState, Release, Secret, Spec, StepId, StepState, ADMIN_LINE, MAIL_PORTS, PASSWORD_PLACEHOLDER, WALLS,
    },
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
MISSING=xz
PACKAGES=apt-get
LISTEN=0.0.0.0:22 users:((\"sshd\",pid=612,fd=3))
LISTEN=[::]:22 users:((\"sshd\",pid=612,fd=4))
INSTALLED=
SERVICE=inactive
";

/// Two DKIM lines as Stalwart 1.2.3 printed them for `query DkimSignature --json --fields ...`.
const RSA_LINE: &str = r#"{"selector":"v1-rsa-20261209","stage":"active","publicKey":"MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAxoifQE8pJ9KLIVa+RE2kcopz6FTNE/GbmGpq2DfPpF73X2Bbb7C3YT+cJgkEY63yx1Lb6vx4ZnfjWHVBvW+NnbRF2TdwapVfRSZp7vdD4N61Slv5z0Bl7fw0EDXAJsqlrkCdih5WTxPlrjsycnjhoJzNXud2T8XYHx3FOGkATvuTOwuEmlEjBxfO58AnXyyo7M4cR5Ila02h4gPOCrZ92kg50GF+ezRdPT0hMgYB8p74aTtUzPMDniCZL+uyTVLGCDDQLEvE5GvTn0/0doA/KhKaW1tyTmIyA+1jCO0s5X0Ag5hl5heGiGpFX+/WJXKC+2xgLQ0wzU+oXneYNzTLpQIDAQAB","domainId":"b","id":"jspusxlgaiqa"}"#;
const ED_LINE: &str = r#"{"selector":"v1-ed25519-20261209","stage":"active","publicKey":"e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=","domainId":"b","id":"jspusw2kaiaa"}"#;

fn healthy_output() -> String {
    let mut text = String::from("SERVICE=active\nREADY=200\nVERSION=stalwart 1.2.4\n");
    for (port, _) in &MAIL_PORTS {
        text.push_str(&format!("LISTEN=[::]:{port} users:((\"stalwart\",pid=1,fd=9))\n"));
    }
    text.push_str("LISTEN=127.0.0.1:8080 users:((\"stalwart\",pid=1,fd=8))\nDISK_PCT=31\nCERT_SELF=1\nCERT_FRESH=1\n");
    text.push_str("DOMAIN={\"name\":\"example.org\",\"id\":\"b\"}\n");
    text.push_str(&format!("DKIM={RSA_LINE}\nDKIM={ED_LINE}\n"));
    text
}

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
    let bad = Release { stalwart: "v1.2.4; rm -rf /".to_string(), cli: "v2.0.1".to_string() };
    assert_eq!(Spec::new("example.org", bad, &limits).unwrap_err().key, "azworkspace-install-version");
    let bad_cli = Release { stalwart: "v1.2.4".to_string(), cli: "latest".to_string() };
    assert_eq!(Spec::new("example.org", bad_cli, &limits).unwrap_err().get("version"), Some("latest"));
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
fn a_script_says_changed_or_unchanged_on_its_last_line_and_no_word_means_changed() {
    assert_eq!(parse_state("VERSION=1\nAZ-STATE=unchanged\n"), StepState::Unchanged);
    assert_eq!(parse_state("AZ-STATE=changed\n"), StepState::Changed);
    assert_eq!(parse_state("nothing\n"), StepState::Changed);
    // the last word counts
    assert_eq!(parse_state("AZ-STATE=unchanged\nAZ-STATE=changed\n"), StepState::Changed);
}

#[test]
fn values_are_the_lines_of_a_key_and_each_is_cut_at_the_cap() {
    let text = "A=1\nAB=2\nA=3\nA=xxxxxxxxxx\n";
    assert_eq!(values(text, "A", 100), vec!["1", "3", "xxxxxxxxxx"]);
    assert_eq!(values(text, "A", 3), vec!["1", "3", "xxx"]);
    assert!(values(text, "C", 3).is_empty());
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
    assert_eq!(report.missing, vec!["xz"]);
    assert_eq!(report.packages.as_deref(), Some("apt-get"));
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
fn missing_tools_block_only_when_there_is_no_package_manager_to_fetch_them() {
    let without_manager = FRESH.replace("PACKAGES=apt-get\n", "");
    let checks = host_checks(&parse_probe(&without_manager, &Limits::default()));
    let tools = checks.iter().find(|c| c.id == "tools").expect("a tools check");
    assert_eq!((tools.level, tools.words.get("tools")), (Level::Fail, Some("xz")));
    assert!(host_checks(&parse_probe(FRESH, &Limits::default())).iter().all(|c| c.id != "tools"));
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

#[test]
fn a_service_that_runs_is_read_with_its_ports_its_certificate_and_its_keys() {
    let report = parse_health(&healthy_output(), &Limits::default());
    assert_eq!(report.service, "active");
    assert_eq!(report.ready, 200);
    assert_eq!(report.version, "stalwart 1.2.4");
    assert_eq!(report.disk_used_pct, Some(31));
    assert_eq!(report.certificate, CertificateState::Temporary);
    assert_eq!(domain_id(&report, "EXAMPLE.org"), Some("b"));
    assert_eq!(domain_id(&report, "other.org"), None);
    let keys = keys_of(&report, "b");
    assert_eq!(keys.len(), 2);
    assert_eq!((keys[0].selector.as_str(), keys[0].algorithm), ("v1-rsa-20261209", DkimAlgorithm::Rsa));
    assert_eq!((keys[1].selector.as_str(), keys[1].algorithm), ("v1-ed25519-20261209", DkimAlgorithm::Ed25519));
    assert!(keys[1].public_key.ends_with('='));
    assert!(keys_of(&report, "z").is_empty());
}

#[test]
fn a_key_that_names_its_type_is_read_by_the_type() {
    let line = r#"DKIM={"selector":"s","stage":"active","@type":"Dkim1Ed25519Sha256","publicKey":"AAAA","domainId":"b"}"#;
    let report = parse_health(line, &Limits::default());
    assert_eq!(report.keys[0].1.algorithm, DkimAlgorithm::Ed25519);
}

#[test]
fn a_key_that_is_retired_or_a_line_that_does_not_read_is_left_out() {
    let text = format!(
        "DKIM={}\nDKIM={{not json\nDKIM={{\"selector\":\"x\"}}\nDKIM={}\n",
        RSA_LINE.replace("\"active\"", "\"retired\""),
        ED_LINE
    );
    let report = parse_health(&text, &Limits::default());
    assert_eq!(report.keys.len(), 1);
    assert_eq!(report.keys[0].1.selector, "v1-ed25519-20261209");
}

#[test]
fn the_number_of_keys_and_domains_read_is_capped() {
    let limits = Limits { dns_records_per_answer: 2, domains: 1, ..Limits::default() };
    let mut text = String::new();
    for _ in 0..5 {
        text.push_str(&format!("DKIM={ED_LINE}\nDOMAIN={{\"name\":\"a.org\",\"id\":\"b\"}}\n"));
    }
    let report = parse_health(&text, &limits);
    assert_eq!((report.keys.len(), report.domains.len()), (2, 1));
}

#[test]
fn a_server_that_is_fine_has_no_check_worse_than_a_warning_for_its_temporary_certificate() {
    let checks = health_checks(&parse_health(&healthy_output(), &Limits::default()));
    assert_eq!(worst(&checks), Level::Warn);
    let certificate = checks.iter().find(|c| c.id == "certificate").unwrap();
    assert_eq!((certificate.level, certificate.fix), (Level::Warn, Some(Fix::GetCertificate)));
    for (port, _) in &MAIL_PORTS {
        let check = checks.iter().find(|c| c.id == format!("port-{port}")).expect("a check per port");
        assert_eq!(check.level, Level::Ok);
        assert_eq!(check.fix, None);
    }
    let trusted = healthy_output().replace("CERT_SELF=1", "CERT_SELF=0");
    assert_eq!(worst(&health_checks(&parse_health(&trusted, &Limits::default()))), Level::Ok);
}

#[test]
fn a_stopped_service_is_a_failure_with_a_restart_and_its_closed_ports_a_warning_only() {
    let report = parse_health("SERVICE=failed\nREADY=000\nDISK_PCT=40\nCERT_NONE=1\n", &Limits::default());
    let checks = health_checks(&report);
    let service = checks.iter().find(|c| c.id == "service").unwrap();
    assert_eq!((service.level, service.fix), (Level::Fail, Some(Fix::RestartService)));
    assert_eq!(service.words.get("state"), Some("failed"));
    assert!(checks.iter().filter(|c| c.id.starts_with("port-")).all(|c| c.level == Level::Warn && c.fix == Some(Fix::OpenPorts)));
    assert!(checks.iter().all(|c| c.id != "ready"), "a stopped service is not asked whether it answers");
}

#[test]
fn a_running_service_with_a_port_that_is_not_open_is_a_failure() {
    let text = healthy_output().replace("LISTEN=[::]:465 users:((\"stalwart\",pid=1,fd=9))\n", "");
    let checks = health_checks(&parse_health(&text, &Limits::default()));
    let closed = checks.iter().find(|c| c.id == "port-465").unwrap();
    assert_eq!((closed.level, closed.fix), (Level::Fail, Some(Fix::OpenPorts)));
}

#[test]
fn a_full_disk_and_a_certificate_that_ends_soon_are_said() {
    let text = healthy_output().replace("DISK_PCT=31", "DISK_PCT=98").replace("CERT_SELF=1\nCERT_FRESH=1", "CERT_SELF=0\nCERT_FRESH=0");
    let report = parse_health(&text, &Limits::default());
    assert_eq!(report.certificate, CertificateState::Expiring);
    let checks = health_checks(&report);
    assert_eq!(checks.iter().find(|c| c.id == "disk").unwrap().level, Level::Fail);
    assert_eq!(checks.iter().find(|c| c.id == "certificate").unwrap().words.key, "azworkspace-check-certificate-expiring");
    let filling = healthy_output().replace("DISK_PCT=31", "DISK_PCT=91");
    assert_eq!(health_checks(&parse_health(&filling, &Limits::default())).iter().find(|c| c.id == "disk").unwrap().level, Level::Warn);
}

fn lines(plan: &str) -> Vec<serde_json::Value> {
    plan.lines().map(|l| serde_json::from_str(l).expect("one JSON object per line")).collect()
}

#[test]
fn the_plan_for_a_domain_is_the_one_the_real_server_took() {
    let plan = lines(&config_plan(&spec(), true));
    // the same objects, in the same order, as scripts/ci/stalwart_setup.py and the exploration runs applied
    assert_eq!(plan[0]["@type"], "upsert");
    assert_eq!(plan[0]["object"], "Domain");
    assert_eq!(plan[0]["matchOn"], serde_json::json!(["name"]));
    let domain = &plan[0]["value"]["dom"];
    assert_eq!(domain["name"], "example.org");
    assert_eq!(domain["dkimManagement"]["@type"], "Automatic");
    assert_eq!(domain["dnsManagement"]["@type"], "Manual");
    assert_eq!(domain["certificateManagement"]["@type"], "Manual");
    assert_eq!((plan[1]["@type"].as_str(), plan[1]["object"].as_str()), (Some("create"), Some("Certificate")));
    assert_eq!(plan[2]["object"], "SystemSettings");
    let settings = &plan[2]["value"];
    assert_eq!((settings["defaultDomainId"].as_str(), settings["defaultHostname"].as_str()), (Some("#dom"), Some("mail.example.org")));
    assert_eq!(settings["defaultCertificateId"], "#cert");
}

#[test]
fn the_plan_without_a_certificate_leaves_the_certificate_and_its_setting_out() {
    let plan = lines(&config_plan(&spec(), false));
    assert!(plan.iter().all(|l| l["object"] != "Certificate"));
    let settings = plan.iter().find(|l| l["object"] == "SystemSettings").unwrap();
    assert!(settings["value"].get("defaultCertificateId").is_none());
}

#[test]
fn every_listener_is_made_once_by_name_and_the_administration_one_is_for_this_computer_only() {
    let plan = lines(&config_plan(&spec(), true));
    let listeners: Vec<&serde_json::Value> = plan.iter().filter(|l| l["object"] == "NetworkListener").collect();
    assert_eq!(listeners.len(), 7);
    let mut names = HashSet::new();
    let mut binds = HashSet::new();
    for line in &listeners {
        assert_eq!((line["@type"].as_str(), line["matchOn"].clone()), (Some("upsert"), serde_json::json!(["name"])));
        let (key, listener) = line["value"].as_object().unwrap().iter().next().unwrap();
        assert!(key.starts_with("ln-"));
        assert!(names.insert(listener["name"].as_str().unwrap().to_string()));
        for bind in listener["bind"].as_object().unwrap().keys() {
            assert!(binds.insert(bind.clone()), "{bind} is bound twice");
        }
    }
    let admin = listeners.iter().find(|l| l["value"]["ln-admin"].is_object()).unwrap();
    assert!(admin["value"]["ln-admin"]["bind"].get("127.0.0.1:8080").is_some(), "the administration is on the loopback");
    for port in [25, 587, 465, 993, 80, 443] {
        assert!(binds.iter().any(|b| b.ends_with(&format!(":{port}"))), "no listener for {port}");
    }
    let implicit: HashSet<&str> = listeners
        .iter()
        .filter_map(|l| l["value"].as_object().unwrap().values().next())
        .filter(|l| l["implicitTls"] == true)
        .filter_map(|l| l["name"].as_str())
        .collect();
    assert_eq!(implicit, HashSet::from(["submissions", "imaps", "https"]));
}

#[test]
fn a_mailbox_plan_holds_the_password_once_and_for_the_given_domain_id() {
    let plan = mailbox_plan("anna", "b", Some(&Secret::new("a password with \"quotes\" and 'ticks'")));
    let parsed = lines(&plan);
    assert_eq!(parsed.len(), 1);
    let account = &parsed[0]["value"]["usr-anna"];
    assert_eq!((account["name"].as_str(), account["domainId"].as_str()), (Some("anna"), Some("b")));
    assert_eq!(account["credentials"]["0"]["secret"], "a password with \"quotes\" and 'ticks'");
    assert_eq!(parsed[0]["matchOn"], serde_json::json!(["name", "domainId"]), "anna at another domain is another mailbox");
    let script = mailbox_script(&plan).unwrap();
    assert!(script.contains("cli apply --file"));
    assert!(script.contains(&plan));
}

#[test]
fn the_install_has_seven_scripts_in_order_and_no_template_word_is_left() {
    let scripts = install_scripts(&spec(), "x86_64-unknown-linux-musl").unwrap();
    let ids: Vec<StepId> = scripts.iter().map(|s| s.id).collect();
    assert_eq!(ids, StepId::ALL.to_vec());
    for step in &scripts {
        assert!(!step.script.contains("@@"), "{:?} has an unfilled place", step.id);
        assert!(step.script.ends_with('\n'));
        assert!(step.id.words().key.starts_with("azworkspace-install-step-"));
    }
}

#[test]
fn no_script_holds_a_secret_of_the_app_because_the_server_makes_its_own() {
    let scripts = install_scripts(&spec(), "x86_64-unknown-linux-musl").unwrap();
    for step in &scripts {
        assert_eq!(step.script, step.shown, "{:?}: with no secret of ours in it the shown text is the script", step.id);
        // a literal secret would be a long run of hexadecimal digits; the only ones are the public hashes of the files
        for word in step.script.split(|c: char| !c.is_ascii_hexdigit()) {
            assert!(word.len() < 32 || crate::stalwart_files::pinned().iter().any(|f| f.sha256 == word), "{:?} holds {word}", step.id);
        }
    }
    let service = scripts.iter().find(|s| s.id == StepId::Service).unwrap();
    assert!(service.script.contains("make_secret() { head -c 24 /dev/urandom"), "the secret is made on the server");
    assert!(service.script.contains("SECRET=$(make_secret)"));
    assert!(!service.script.lines().any(|l| l.starts_with("SECRET='") && l.trim_end() != "SECRET=''"), "the app does not send a secret");
}

#[test]
fn a_second_run_of_the_service_step_reads_the_secret_back_instead_of_making_a_new_one() {
    let service = install_scripts(&spec(), "x86_64-unknown-linux-musl").unwrap().into_iter().find(|s| s.id == StepId::Service).unwrap();
    let read = service.script.find("sed -n 's/^STALWART_PASSWORD=//p' /etc/stalwart/cli.env").expect("reads the file");
    let make = service.script.find("SECRET=$(make_secret)").expect("makes a secret");
    assert!(read < make, "the file is read first");
    assert!(service.script.contains("if [ -z \"$SECRET\" ]; then"), "a secret is made only when the file has none");
    assert!(service.script.contains("AZ-ERROR=no-random"), "a server without a random source fails with a code");
    // the file of the tool is the only place it is written to; the server gets its hash
    let written: Vec<&str> = service.script.lines().filter(|l| l.starts_with("printf") && l.contains("\"$SECRET\"")).collect();
    assert!(written.len() == 1 && written[0].contains("STALWART_PASSWORD="), "{written:?}");
    assert!(service.script.contains("admin_line \"$SECRET\" > ") && !service.script.contains("admin:%s"));
}

#[test]
fn the_mail_server_stands_behind_the_same_walls_in_both_runs() {
    let scripts = install_scripts(&spec(), "x86_64-unknown-linux-musl").unwrap();
    let service = &scripts.iter().find(|s| s.id == StepId::Service).unwrap().script;
    let recovery = scripts.iter().find_map(|s| s.script.lines().find(|line| line.contains("--unit=stalwart-recovery"))).unwrap();
    for wall in WALLS {
        assert_eq!(service.lines().filter(|line| *line == wall).count(), 1, "{wall}");
        assert!(recovery.contains(&format!("-p '{wall}'")), "{wall}");
    }
    for wall in ["RestrictNamespaces=true", "ProtectProc=invisible", "ProtectSystem=strict", "SystemCallErrorNumber=ENOSYS", "TasksMax=4096"] {
        assert!(WALLS.contains(&wall), "{wall}");
    }
    // The list that is open comes first: systemd takes the kind of the first line for the whole.
    let at = |start: &str| WALLS.iter().position(|wall| wall.starts_with(start)).unwrap();
    let (open, taken) = (at("SystemCallFilter=@system-service"), at("SystemCallFilter=~"));
    assert!(open < taken);
    for call in ["@aio", "@keyring", "@setuid", "splice", "vmsplice", "userfaultfd", "process_vm_readv"] {
        assert!(WALLS[taken]["SystemCallFilter=~".len()..].split(' ').any(|word| word == call), "{call}: {}", WALLS[taken]);
    }
}

/// The value was made with the server itself, which takes the secret and refuses the hash (Stalwart 1.3.2, by hand).
#[test]
#[cfg(unix)]
fn the_line_for_the_server_holds_the_hash_of_the_secret() {
    let script = format!("{ADMIN_LINE}\nadmin_line 0123456789abcdef0123456789abcdef0123456789abcdef");
    let done = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&done.stdout), "STALWART_RECOVERY_ADMIN=admin:{SHA256}NMJuFUurX/VE8p+HR6aR0P7dO4pRZV8n0PWFsbJ1OXA=\n");
}

#[test]
fn a_mailbox_with_no_password_given_gets_one_that_the_server_makes_and_prints_once() {
    let plan = mailbox_plan("anna", "b", None);
    assert!(plan.contains(PASSWORD_PLACEHOLDER));
    let script = mailbox_script(&plan).unwrap();
    assert!(script.contains("PASSWORD=$(make_secret)"));
    assert!(script.contains("put_password '@@PASSWORD@@' \"$TMP/mailbox.ndjson\"\n"));
    let apply = script.find("cli apply --file").unwrap();
    let print = script.find("echo \"AZ-SECRET=$PASSWORD\"").unwrap();
    assert!(print > apply, "the password is printed only after the tool took the plan");
    // a password the user typed is not made again and not printed
    let given = mailbox_script(&mailbox_plan("anna", "b", Some(&Secret::new("typed-by-the-user")))).unwrap();
    assert!(!given.contains("make_secret") && !given.contains("AZ-SECRET"));
}

#[test]
fn the_reveal_script_prints_one_line_and_the_reader_finds_the_secret_in_it() {
    let script = reveal_script();
    assert!(script.contains("/etc/stalwart/cli.env"));
    let limits = Limits::default();
    let found = parse_secret("noise\nAZ-SECRET=0123abcd\n", &limits).unwrap();
    assert_eq!(found.expose(), "0123abcd");
    assert!(parse_secret("AZ-SECRET=\n", &limits).is_none());
    assert!(parse_secret("nothing\n", &limits).is_none());
}

#[test]
fn no_script_has_the_secret_in_an_argument_and_the_tool_gets_it_from_a_file() {
    let scripts = install_scripts(&spec(), "x86_64-unknown-linux-musl").unwrap();
    for step in &scripts {
        assert!(!step.script.contains("--password"), "{:?} passes a password as an argument", step.id);
    }
    let configure = scripts.iter().find(|s| s.id == StepId::Configure).unwrap();
    assert!(configure.script.contains(". /etc/stalwart/cli.env"));
    // and a failed apply is not hidden
    for line in configure.script.lines().filter(|l| l.contains("cli apply")) {
        assert!(!line.contains("|| true"), "{line}");
    }
    assert!(configure.script.contains("trap finish EXIT"), "the server must be started again however the block ends");
}

#[test]
fn the_download_checks_the_checksum_before_it_installs_anything() {
    let scripts = install_scripts(&spec(), "aarch64-unknown-linux-musl").unwrap();
    let download = scripts.iter().find(|s| s.id == StepId::Download).unwrap();
    let text = &download.script;
    assert!(text.contains("VER='v1.4.0'") && text.contains("CLI_VER='v2.0.1'") && text.contains("TRIPLE='aarch64-unknown-linux-musl'"));
    let check = text.find("checksum:").expect("a checksum check");
    let install = text.find("install -m 0755").expect("an install");
    assert!(check < install);
    assert!(text.contains("get stalwart.tar.gz 5ecca4e9198e5ff8c98e53d019fd5847da133f4db73c649b59dc2a78c62b6f41 66944595 'https://github.com/"), "the hash is in the script, not beside the file");
    assert!(text.contains("https://github.com/stalwartlabs/stalwart/releases/download/") && text.contains("https://github.com/stalwartlabs/cli/releases/download/"));
}

#[test]
fn the_firewall_step_opens_only_the_public_ports_of_the_listeners() {
    let scripts = install_scripts(&spec(), "x86_64-unknown-linux-musl").unwrap();
    let firewall = scripts.iter().find(|s| s.id == StepId::Firewall).unwrap();
    let ports = firewall.script.lines().find(|l| l.starts_with("PORTS=")).unwrap();
    let mut listed: Vec<u16> = ports.trim_start_matches("PORTS='").trim_end_matches('\'').split(' ').map(|p| p.parse().unwrap()).collect();
    listed.sort_unstable();
    let mut wanted: Vec<u16> = MAIL_PORTS.iter().map(|(p, _)| *p).collect();
    wanted.sort_unstable();
    assert_eq!(listed, wanted);
    assert!(!listed.contains(&8080), "the administration port is never opened");
}

#[test]
fn a_domain_with_a_quote_cannot_get_out_of_its_word() {
    // normalize_name refuses it before it can get anywhere near a script
    assert!(Spec::new("exa'mple.org", Release::default(), &Limits::default()).is_err());
    assert!(Spec::new("example.org;id", Release::default(), &Limits::default()).is_err());
}

/// `sh -n` reads a script and says whether it is valid shell, without running it.
#[cfg(unix)]
fn assert_valid_shell(name: &str, script: &str) {
    use std::io::Write;
    let dir = azul_storage::testing::TempDir::new("plan-shell");
    let path = dir.path().join("script.sh");
    std::fs::File::create(&path).unwrap().write_all(script.as_bytes()).unwrap();
    let out = std::process::Command::new("sh").arg("-n").arg(&path).output().unwrap();
    assert!(out.status.success(), "{name} is not valid shell: {}\n{script}", String::from_utf8_lossy(&out.stderr));
}

#[cfg(unix)]
#[cfg(unix)]
#[test]
fn every_script_is_valid_shell() {
    for step in install_scripts(&spec(), "x86_64-unknown-linux-musl").unwrap() {
        assert_valid_shell(step.id.name(), &step.script);
    }
    assert_valid_shell("health", &health_script(&spec(), false));
    assert_valid_shell("health+keys", &health_script(&spec(), true));
    assert_valid_shell("domains", &domains_script());
    assert_valid_shell("undo", &undo_script());
    assert_valid_shell("reveal", &reveal_script());
    assert_valid_shell("generated mailbox", &mailbox_script(&mailbox_plan("anna", "b", None)).unwrap());
    assert_valid_shell("mailbox", &mailbox_script(&mailbox_plan("anna", "b", Some(&Secret::new("pw")))).unwrap());
}

#[cfg(unix)]
#[test]
fn the_connect_step_and_the_probe_run_on_this_computer_and_say_what_they_should() {
    // the connect step is a plain "nothing to do"
    let connect = script_for(StepId::Connect, &spec(), "x86_64-unknown-linux-musl").unwrap();
    let out = std::process::Command::new("sh").arg("-c").arg(&connect.script).output().unwrap();
    assert_eq!(parse_state(&String::from_utf8_lossy(&out.stdout)), StepState::Unchanged);
    // the probe is read-only: run it here and read what it printed (this computer is a Linux or a Mac)
    let probe = script_for(StepId::HostCheck, &spec(), "x86_64-unknown-linux-musl").unwrap();
    let out = std::process::Command::new("sh").arg("-c").arg(&probe.script).output().unwrap();
    let report = parse_probe(&String::from_utf8_lossy(&out.stdout), &Limits::default());
    assert!(!report.kernel.is_empty() && !report.arch.is_empty());
}

#[test]
fn the_health_script_waits_longer_when_it_reads_the_keys() {
    assert!(health_script(&spec(), true).contains("seq 1 60"));
    assert!(health_script(&spec(), false).contains("seq 1 3"));
    assert!(health_script(&spec(), true).contains("DKIM="));
    assert!(!health_script(&spec(), false).contains("DKIM="));
}

#[test]
fn the_undo_stops_and_removes_the_service_and_leaves_the_data() {
    let script = undo_script();
    assert!(script.contains("systemctl stop stalwart.service") && script.contains("rm -f /etc/systemd/system/stalwart.service"));
    assert!(!script.contains("/var/lib/stalwart") && !script.contains("rm -rf"));
}

/// Writes the scripts of an install for the processor of this machine into the folder `AZ_MAIL_SCRIPTS`, so that they can be run by hand on a server that
/// is thrown away afterwards: 1-download.sh, 2-service.sh, 3-configure.sh, 4-verify.sh, 5-rotate.sh, 6-restart.sh, 7-undo.sh.
#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "writes files: AZ_MAIL_SCRIPTS=DIR")]
fn the_scripts_of_an_install_as_files() {
    let to = std::path::PathBuf::from(std::env::var("AZ_MAIL_SCRIPTS").expect("AZ_MAIL_SCRIPTS names a folder"));
    let triple = triple_for(std::env::var("AZ_MAIL_ARCH").as_deref().unwrap_or(std::env::consts::ARCH)).unwrap();
    let spec = Spec::approved("mail-try.example.org", &crate::stalwart_approved::Approved::default(), &Limits::default()).unwrap();
    let step = |step| script_for(step, &spec, triple).unwrap().script;
    let scripts = [
        ("1-download", step(StepId::Download)),
        ("2-service", step(StepId::Service)),
        ("3-configure", step(StepId::Configure)),
        ("4-verify", step(StepId::Verify)),
        ("5-rotate", crate::access::mail::rotate_admin_script()),
        ("6-restart", restart_script()),
        ("7-undo", undo_script()),
    ];
    for (name, script) in scripts {
        std::fs::write(to.join(format!("{name}.sh")), script).unwrap();
    }
}
