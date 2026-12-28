use super::*;
use crate::{
    lock_cases::{stands, Act, Lane, Tried, CASES},
    lock_told::Locks,
};

/// What a fresh Windows Server 2025 answered on 28 December 2026, over ssh.
const WINDOWS: &str = "AZ-system=windows\nAZ-name=Microsoft Windows Server 2025 Standard\nAZ-build=26100\nAZ-memory-kb=8382140\nAZ-memory-free-kb=5314884\nAZ-cores=4\n\
AZ-processor=x86_64\nAZ-disk-free-kb=187298960\nAZ-rights=administrator\nAZ-came=ssh\nAZ-rdp-in-use=no\nAZ-winrm-in-use=no\nAZ-profiles=Private\nAZ-rdp=off\nAZ-winrm=off\n\
AZ-ssh=open\nAZ-ssh-ways=publickey\nAZ-ssh-key-file=good\nAZ-defender=on\nAZ-defender-folders=off\nAZ-defender-stopped=0\nAZ-machines=no\nAZ-programs=\nAZ-azci=missing\nAZ-end=yes\n";
/// What an Ubuntu 24.04 answered on the same day.
const LINUX: &str = "AZ-system=linux\nAZ-name=Ubuntu 24.04.5 LTS\nAZ-processor=x86_64\nAZ-cores=4\nAZ-memory-kb=16366132\nAZ-memory-free-kb=13992136\nAZ-disk-free-kb=124755236\n\
AZ-rights=user\nAZ-came=ssh\nAZ-ssh-ways=publickey\nAZ-listens=22 \nAZ-walls=lockdown,capability,landlock,yama,apparmor\nAZ-user-service=yes\nAZ-lingers=yes\nAZ-machines=yes\n\
AZ-programs= git cc clang python3 tar curl\nAZ-azci=missing\nAZ-end=yes\n";

/// The answer with one line more; the last one counts.
fn with(answer: &str, more: &str) -> Facts {
    read(&answer.replace("AZ-end=yes\n", &format!("{more}\nAZ-end=yes\n"))).unwrap()
}

fn without(answer: &str, name: &str) -> Facts {
    let kept: Vec<&str> = answer.lines().filter(|line| !line.starts_with(&format!("AZ-{name}="))).collect();
    read(&kept.join("\n")).unwrap()
}

fn about(facts: &Facts, about: About) -> Finding {
    judge(facts, &[]).into_iter().find(|finding| finding.about == about).unwrap_or_else(|| panic!("{about:?}"))
}

fn looks(facts: &Facts) -> Vec<About> {
    judge(facts, &[]).into_iter().filter(|finding| finding.level != Level::Fine).map(|finding| finding.about).collect()
}

#[test]
fn a_closed_windows_and_a_plain_linux_have_nothing_to_look_at() {
    for answer in [WINDOWS, LINUX] {
        let facts = read(answer).unwrap();
        assert_eq!(looks(&facts), []);
        assert_eq!(exit_code(&judge(&facts, &[])), 0);
    }
    assert!(about(&read(WINDOWS).unwrap(), About::Memory).what.starts_with("8 GB of memory: ready-made programs, and one build"));
    assert!(about(&read(WINDOWS).unwrap(), About::Processor).what.contains("4 cores: takes programs for Windows on x86-64"));
    assert!(about(&read(LINUX).unwrap(), About::Memory).what.contains("programs and builds"));
}

#[test]
fn a_machine_that_cannot_hold_virtual_machines_says_why_and_is_no_fault() {
    let said = about(&read(WINDOWS).unwrap(), About::Machines);
    assert!(said.level == Level::Fine && said.what.contains("the processor does not offer it here"), "{}", said.what);
    assert_eq!(about(&read(LINUX).unwrap(), About::Machines).what, "the processor can hold virtual machines");
}

#[test]
fn an_open_remote_desktop_is_named_with_the_line_that_closes_it() {
    let facts = with(WINDOWS, "AZ-rdp=open\nAZ-winrm=open");
    assert_eq!(looks(&facts), [About::Rdp, About::WinRm]);
    assert_eq!(about(&facts, About::Rdp).press, Press::Type("azci native server --close rdp".to_string()));
    assert_eq!(about(&facts, About::WinRm).press, Press::Type("azci native server --close winrm".to_string()));
    assert_eq!(exit_code(&judge(&facts, &[])), 3);
    for door in ["closed", "some", "off"] {
        assert_eq!(looks(&with(WINDOWS, &format!("AZ-rdp={door}"))), []);
    }
}

#[test]
fn the_way_that_somebody_came_in_is_never_offered_for_closing() {
    for more in ["AZ-rdp=open\nAZ-came=rdp", "AZ-rdp=open\nAZ-rdp-in-use=yes"] {
        assert!(matches!(about(&with(WINDOWS, more), About::Rdp).press, Press::Do(_)), "{more}");
    }
    assert!(matches!(about(&with(WINDOWS, "AZ-winrm=open\nAZ-winrm-in-use=yes"), About::WinRm).press, Press::Do(_)));
}

#[test]
fn what_the_machine_did_not_say_is_not_fine() {
    for (name, of) in [("rdp", About::Rdp), ("winrm", About::WinRm), ("ssh-ways", About::SshPassword), ("defender", About::Defender), ("memory-kb", About::Memory), ("rights", About::Rights)] {
        assert_eq!(about(&without(WINDOWS, name), of).level, Level::NotKnown, "{name}");
    }
    for (name, of) in [("listens", About::Ports), ("walls", About::Walls), ("machines", About::Machines), ("lingers", About::Service), ("processor", About::Processor), ("disk-free-kb", About::Disk)] {
        assert_eq!(about(&without(LINUX, name), of).level, Level::NotKnown, "{name}");
    }
    assert_eq!(with(WINDOWS, "AZ-rdp=perhaps").rdp, None);
}

#[test]
fn both_ways_of_a_password_are_seen() {
    for ways in ["publickey,password", "publickey,keyboard-interactive", "password"] {
        for answer in [WINDOWS, LINUX] {
            assert_eq!(looks(&with(answer, &format!("AZ-ssh-ways={ways}"))), [About::SshPassword], "{ways}");
        }
    }
    assert!(about(&with(LINUX, "AZ-ssh-ways=publickey,password,keyboard-interactive"), About::SshPassword).what.contains("password and keyboard-interactive"));
}

#[test]
fn the_traps_of_ssh_on_windows() {
    assert_eq!(looks(&with(WINDOWS, "AZ-ssh-key-file=loose")), [About::SshKeyFile]);
    assert_eq!(looks(&with(WINDOWS, "AZ-ssh=closed")), [About::SshReach]);
    // a machine without ssh hears nothing of it: azci does not need it
    let off = read(&WINDOWS.replace("AZ-ssh=open\nAZ-ssh-ways=publickey\nAZ-ssh-key-file=good", "AZ-ssh=missing\nAZ-ssh-key-file=loose")).unwrap();
    assert_eq!(looks(&off), []);
}

#[test]
fn small_machines_and_other_processors_are_named() {
    assert_eq!(looks(&with(LINUX, "AZ-memory-kb=2014000\nAZ-disk-free-kb=9000000")), [About::Memory, About::Disk]);
    assert_eq!(looks(&with(LINUX, "AZ-memory-kb=4025000")), []);
    assert_eq!(looks(&with(LINUX, "AZ-processor=riscv64")), [About::Processor]);
    assert!(about(&with(LINUX, "AZ-processor=aarch64"), About::Processor).what.ends_with("takes programs for Linux on ARM64"));
}

#[test]
fn linux_services_ports_and_walls() {
    assert_eq!(looks(&with(LINUX, "AZ-listens=22 80 6379 27017")), [About::Ports]);
    assert_eq!(looks(&with(LINUX, "AZ-walls=lockdown,yama")), [About::Walls]);
    assert_eq!(about(&with(LINUX, "AZ-lingers=no"), About::Service).press, Press::Type("loginctl enable-linger".to_string()));
    assert_eq!(looks(&with(LINUX, "AZ-user-service=no")), [About::Service]);
}

#[test]
fn defender_is_told_and_never_changed() {
    let stopped = about(&with(WINDOWS, "AZ-defender-stopped=2"), About::Defender);
    assert_eq!(stopped.level, Level::Look);
    assert!(stopped.what.contains("2 programs") && matches!(stopped.press, Press::Do(_)));
    assert_eq!(about(&with(WINDOWS, "AZ-defender-folders=on"), About::Defender).level, Level::Look);
}

#[test]
fn a_missing_program_is_named_only_when_the_jobs_need_it() {
    let facts = read(WINDOWS).unwrap();
    assert!(!judge(&facts, &[]).iter().any(|finding| matches!(finding.about, About::Program(_))));
    let found = judge(&facts, &[Tool::Git, Tool::Msvc]);
    assert_eq!(found.iter().filter(|finding| finding.level == Level::Look).map(|finding| finding.about).collect::<Vec<_>>(), [About::Program(Tool::Git), About::Program(Tool::Msvc)]);
    let linux = judge(&read(LINUX).unwrap(), &[Tool::Python, Tool::Cc]);
    assert!(linux.iter().all(|finding| finding.level == Level::Fine));
}

#[test]
fn an_answer_that_is_cut_or_strange_is_an_error() {
    assert!(read("").is_err());
    assert!(read(&WINDOWS.replace("AZ-end=yes\n", "")).is_err());
    assert!(read("AZ-system=plan9\nAZ-end=yes\n").is_err());
    assert!(read(&format!("{WINDOWS}{}", "x".repeat(MOST_ANSWER))).is_err());
    // a number that is none and a name with a control character
    assert_eq!(with(WINDOWS, "AZ-cores=many").cores, None);
    assert_eq!(with(WINDOWS, "AZ-name=a\u{1b}[2Jb").name.as_deref(), Some("a [2Jb"));
}

#[test]
fn the_findings_are_data() {
    let facts = with(WINDOWS, "AZ-rdp=open");
    let value = to_json(&facts, None, &judge(&facts, &[Tool::Git]));
    let rows = value["findings"].as_array().unwrap();
    let rdp = rows.iter().find(|row| row["about"] == "rdp").unwrap();
    assert_eq!((rdp["level"].as_str(), rdp["press"]["type"].as_str()), (Some("look"), Some("azci native server --close rdp")));
    assert!(rows.iter().all(|row| !row["what"].as_str().unwrap().is_empty()));
    assert_eq!(value["machine"]["build"], 26100);
}

#[test]
fn the_words_of_the_command() {
    let words = |text: &str| parse(&text.split_whitespace().map(str::to_string).collect::<Vec<_>>());
    assert_eq!(words("--machine --node box --needs git,msvc,git --json"), Ok(Options { node: Some("box".to_string()), needs: vec![Tool::Git, Tool::Msvc], json: true, locks: Look::Last }));
    assert_eq!(words("--machine --try").map(|options| options.locks), Ok(Look::Try));
    for bad in ["--machine --try --node box", "--machine --node", "--machine --node --json", "--machine --needs", "--machine --needs perl", "--machine ci.yml"] {
        assert!(words(bad).is_err(), "{bad}");
    }
}

/// The probes only read: no word in them changes a machine.
#[test]
fn the_probes_change_nothing() {
    for word in ["Set-", "New-Item", "New-Net", "Remove-", "Enable-", "Disable-", "Start-", "Stop-", "Add-", "Install-", "reg add", "Restart-"] {
        assert!(!WINDOWS_PROBE.contains(word), "{word}");
    }
    for word in ["sudo", "rm ", "mv ", "tee ", "systemctl start", "enable", "apt", " > "] {
        assert!(!LINUX_PROBE.contains(word), "{word}");
    }
    assert!(WINDOWS_PROBE.is_ascii() && LINUX_PROBE.is_ascii());
}

#[cfg(target_os = "linux")]
#[test]
fn this_machine_answers() {
    let facts = here().unwrap();
    assert!(facts.cores.is_some() && facts.memory_kb.is_some() && facts.disk_free_kb.is_some(), "{facts:?}");
}

fn told(tried_ms: Option<u64>, said: &dyn Fn(Act) -> Option<Tried>) -> Told {
    let locks = Locks { kind: crate::lock_cases::Kind::Native, walls: Vec::new() };
    Told { locks, tried_ms, cases: CASES.into_iter().map(|case| (case, stands(Lane::LinuxBox, case, said))).collect() }
}

#[test]
fn a_lock_that_let_a_job_through_is_named_and_one_that_was_not_tried_is_not_fine() {
    let refused = |act: Act| (act.cost() == Cost::Nothing).then_some(Tried::Refused);
    let good = locks(&told(Some(1_000), &refused), 61_000);
    assert_eq!((good.len(), good[0].level, exit_code(&good)), (1, Level::Fine, 0), "{good:?}");
    assert!(good[0].what.contains("refused 22 of 22 things") && good[0].what.contains("ago") && good[0].what.contains("use up the memory"), "{}", good[0].what);
    // nobody has tried it
    let new = locks(&told(None, &|_| None), 61_000);
    assert_eq!((new.len(), new[0].level, &new[0].press), (1, Level::NotKnown, &Press::Type("azci check --machine --try".to_string())));
    // one act got through, another one could not be tried
    let some = locks(&told(Some(1_000), &|act| match act {
        Act::ConnectLoopback => Some(Tried::GotOut),
        Act::ListProcesses => Some(Tried::NotTried),
        _ => refused(act),
    }), 61_000);
    assert_eq!(some.iter().map(|finding| finding.level).collect::<Vec<_>>(), [Level::Look, Level::NotKnown, Level::Fine]);
    assert!(some[2].what.contains("refused 20 of 22 things") && some[0].what.ends_with("a job could reach the servers on this machine") && some[1].what.contains("see the processes of others"), "{some:?}");
    assert_eq!(exit_code(&some), 3);
}
