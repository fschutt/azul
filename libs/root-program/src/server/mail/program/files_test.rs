use azlin_orders::testing::{content, Bed};

use super::*;

fn bed(name: &str) -> Bed {
    let bed = Bed::new(name, "azlin-root");
    for folder in ["/etc/systemd", "/etc/systemd/system", "/etc/stalwart"] {
        bed.home.place().make_folder(Path::new(folder), 0o755).unwrap();
    }
    bed
}

fn version(text: &str) -> Version {
    Version::try_from(text).unwrap()
}

#[test]
fn the_service_says_which_program_runs() {
    let bed = bed("mail-unit");
    let place = bed.home.place();
    assert_eq!(program(place), Program::None);
    bed.put(UNIT, &unit(version("1.4.0")));
    assert_eq!(program(place), Program::Is(version("1.4.0")));
    let ours = "ExecStart=/opt/stalwart/1.4.0/stalwart --config=/etc/stalwart/config.json\n";
    for other in [
        "",
        "ExecStart=/usr/bin/stalwart --config=/etc/stalwart/config.json\n",
        "ExecStart=/opt/stalwart/bin/stalwart --config=/etc/stalwart/config.json\n",
        "ExecStart=/opt/stalwart/../../bin/sh/stalwart -c x\n",
        // two starts, or something before the start
        &format!("{ours}{ours}"),
        &format!("ExecStartPre=/bin/sh -c x\n{ours}"),
    ] {
        bed.put(UNIT, other);
        assert_eq!(program(place), Program::Other, "{other:?}");
    }
}

#[test]
fn the_mail_server_runs_with_few_rights() {
    let unit = unit(version("1.4.0"));
    for line in ["User=stalwart", "NoNewPrivileges=true", "ProtectSystem=strict", "StateDirectory=stalwart", "Restart=on-failure"] {
        assert_eq!(unit.lines().filter(|found| *found == line).count(), 1, "{line}");
    }
    assert!(!unit.contains("root\n") && !unit.contains("ReadWritePaths"));
}

#[test]
fn the_service_has_every_wall_and_takes_these_calls_out() {
    let unit = unit(version("1.4.0"));
    for wall in WALLS {
        assert_eq!(unit.lines().filter(|found| *found == wall).count(), 1, "{wall}");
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

/// The password itself is in one file, which only root reads. The mail server gets the hash.
#[test]
fn only_one_file_has_the_password() {
    let password = SecretText::new("0123456789abcdef".to_string());
    let files = all(version("1.4.0"), &DnsName::try_from("mail.example.org".to_string()).unwrap(), &password);
    let with: Vec<Part> = files.iter().filter(|file| String::from_utf8_lossy(&file.content.bytes).contains(password.expose())).map(|file| file.part).collect();
    assert_eq!(with, [Part::Administrator]);
    for file in &files {
        assert_eq!(file.content.mode, if [Part::Environment, Part::Administrator].contains(&file.part) { 0o600 } else { 0o644 }, "{:?}", file.part);
    }
}

#[test]
fn a_file_that_was_changed_is_found() {
    let bed = bed("mail-files");
    let place = bed.home.place();
    let [wanted, ..] = all(version("1.4.0"), &DnsName::try_from("mail.example.org".to_string()).unwrap(), &SecretText::new("x".to_string()));
    let is = |is| Some(Difference { part: Part::Settings, is });
    assert_eq!(wanted.differs(place), is(Is::Missing));
    place.put(Path::new(wanted.path), &wanted.content).unwrap();
    assert_eq!(wanted.differs(place), None);
    place.put(Path::new(wanted.path), &content("{}")).unwrap();
    assert_eq!(wanted.differs(place), is(Is::Different));
    // the right text, and everybody can write in it
    std::fs::set_permissions(bed.at(wanted.path), std::os::unix::fs::PermissionsExt::from_mode(0o666)).unwrap();
    assert_eq!(wanted.differs(place), is(Is::NotKnown));
}

#[test]
fn a_folder_with_another_name_is_no_version() {
    let bed = bed("mail-brought");
    let place = bed.home.place();
    assert_eq!(brought(place), Seen::Known(BTreeSet::new()));
    for folder in ["/opt", "/opt/stalwart", "/opt/stalwart/1.4.0", "/opt/stalwart/1.5.0", "/opt/stalwart/releases"] {
        place.make_folder(Path::new(folder), 0o755).unwrap();
    }
    bed.put("/opt/stalwart/1.4.0/stalwart", "program");
    bed.put("/opt/stalwart/releases/stalwart", "program");
    assert_eq!(brought(place), Seen::Known(BTreeSet::from([version("1.4.0")])));
}
