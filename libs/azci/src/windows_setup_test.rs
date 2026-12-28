use super::*;

#[test]
fn the_line_needs_a_network_and_an_address() {
    let id = "ab".repeat(48);
    let at = format!("{id}@203.0.113.7:7477");
    let words = |text: &str| parse(&text.replace("AT", &at).split_whitespace().collect::<Vec<_>>());
    assert_eq!(words("--undo"), Ok(Wanted::Undo));
    assert_eq!(words(""), Ok(Wanted::Again));
    let join = Wanted::Join { network: "home".to_string(), at: at.clone(), name: Some("win".to_string()), programs: Some("box".to_string()) };
    assert_eq!(words("--join home --at AT --name win --allow-programs box"), Ok(join));
    for bad in ["--join home", "--at AT", "--join --at AT", "--join home --at 203.0.113.7", "--join home --at x@host:7477", "--join home --at AT --yes 1", "--undo --join home"] {
        assert!(words(bad).is_err(), "{bad:?}");
    }
    assert_eq!(address(&at).unwrap().ip().to_string(), "203.0.113.7");
}

#[test]
fn the_script_names_the_folders_and_the_file_that_azci_reads() {
    for word in ["'exe-account'", "__serve", "'azci-listener'", "'Azlin'", "-LocalUser", "ExecutionTimeLimit"] {
        assert!(SCRIPT.contains(word), "{word}");
    }
    assert!(SCRIPT.is_ascii());
}
