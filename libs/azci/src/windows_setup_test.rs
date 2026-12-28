use super::*;

#[test]
fn the_line_needs_a_network_and_an_address() {
    let id = "9c8a62b5".repeat(8);
    let at = format!("{id}@203.0.113.7:7477");
    let words = |text: &str| parse(&text.replace("AT", &at).split_whitespace().collect::<Vec<_>>());
    assert_eq!(words("--undo"), Ok(Wanted::Undo));
    assert_eq!(words(""), Ok(Wanted::Again));
    let join = Wanted::Join { network: "home".to_string(), at: at.clone(), id: Some("a1b2c3".to_string()), name: Some("win".to_string()), programs: Some("box".to_string()), folder: None };
    assert_eq!(words("--join home --at AT --id a1b2c3 --name win --allow-programs box"), Ok(join));
    let Ok(Wanted::Join { folder: Some(folder), .. }) = words("--join home --at AT --folder D:\\azci") else { panic!("the folder is not taken") };
    assert_eq!(folder, "D:\\azci");
    for bad in ["--join home", "--at AT", "--join --at AT", "--join home --at x@host:7477", "--join home --at AT --yes 1", "--undo --join home"] {
        assert!(words(bad).is_err(), "{bad:?}");
    }
    assert_eq!(address(&at).unwrap().ip().to_string(), "203.0.113.7");
    assert!(words("--join home --at 203.0.113.7").is_ok());
}

#[test]
fn the_script_names_the_folders_and_the_file_that_azci_reads() {
    for word in ["'azci-look'", "'look'", "__serve", "'azci-listener'", "'Azlin'", "__exe-look", "ExecutionTimeLimit", "service.log", "[switch]$Later", "[switch]$Start,"] {
        assert!(SCRIPT.contains(word), "{word}");
    }
    assert!(SCRIPT.is_ascii());
}

fn facts(more: &str) -> Facts {
    machine_check::read(&format!("AZ-system=windows\nAZ-came=ssh\nAZ-rdp=open\nAZ-winrm=open\nAZ-rdp-in-use=no\nAZ-winrm-in-use=no\n{more}\nAZ-end=yes\n")).unwrap()
}

#[test]
fn a_way_in_is_closed_only_when_nobody_uses_it() {
    assert_eq!(parse(&["--close", "rdp"]), Ok(Wanted::Close(Remote::Rdp)));
    assert_eq!(parse(&["--close", "winrm"]), Ok(Wanted::Close(Remote::WinRm)));
    assert!(parse(&["--close", "ssh"]).is_err() && parse(&["--close"]).is_err());
    assert_eq!(parse(&["--defender", "jobs-left-out"]), Ok(Wanted::Defender(Choice::JobsLeftOut)));
    assert!(parse(&["--defender", "off"]).is_err() && parse(&["--defender"]).is_err());
    assert_eq!(Remote::Rdp.may_close(&facts("")), May::Yes);
    assert_eq!(Remote::Rdp.may_close(&facts("AZ-came=rdp")), May::InUse);
    assert_eq!(Remote::Rdp.may_close(&facts("AZ-rdp-in-use=yes")), May::InUse);
    // WinRM is in use, and Remote Desktop may still be closed
    assert_eq!(Remote::Rdp.may_close(&facts("AZ-winrm-in-use=yes")), May::Yes);
    assert_eq!(Remote::WinRm.may_close(&facts("AZ-winrm-in-use=yes")), May::InUse);
    for (more, what) in [("AZ-rdp=closed", May::ClosedAlready), ("AZ-rdp=off", May::ClosedAlready), ("AZ-rdp=some", May::NamedOnly), ("AZ-rdp=?", May::NotKnown), ("AZ-rdp-in-use=?", May::NotKnown), ("AZ-came=?", May::NotKnown)] {
        assert_eq!(Remote::Rdp.may_close(&facts(more)), what, "{more}");
    }
}

#[test]
fn only_a_typed_yes_is_a_yes() {
    assert!(is_yes("y\n") && is_yes(" yes \r\n"));
    for no in ["", "\n", "n", "ye", "j\n", "yesterday"] {
        assert!(!is_yes(no), "{no:?}");
    }
}

#[cfg(windows)]
#[test]
fn the_script_knows_the_accounts_of_programs_by_the_words_that_azci_gives_them() {
    assert!(SCRIPT.contains(crate::exe_account_windows::MARK));
}
