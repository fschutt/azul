use super::*;

#[test]
fn a_target_is_user_at_host_and_maybe_a_port() {
    assert_eq!(parse_target("me@box"), Ok(("me@box".to_string(), 22)));
    assert_eq!(parse_target("me@127.0.0.1:5022"), Ok(("me@127.0.0.1".to_string(), 5022)));
    for bad in ["box", "me@", "@box", "me@box:x", "-oProxyCommand=x@box", "me@bo x"] {
        assert!(parse_target(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_quoted_word_stays_one_word_for_the_shell() {
    assert_eq!(quote("echo $HOME"), "'echo $HOME'");
    assert_eq!(quote("it's"), "'it'\\''s'");
}

#[test]
fn a_node_survives_its_text() {
    let node = Node {
        name: "vm".to_string(),
        login: "me@127.0.0.1".to_string(),
        port: 5022,
        key: PathBuf::from("/home/me/a key=1"),
    };
    assert_eq!(Node::parse("vm", &node.to_text()), Some(node));
    assert_eq!(Node::parse("vm", "port=1\n"), None);
}

#[test]
fn a_node_name_cannot_leave_the_folder() {
    assert!(valid_name("lima-1.local"));
    for bad in ["", "..", "a/b", "-x", ".hidden"] {
        assert!(!valid_name(bad), "{bad}");
    }
}

#[test]
fn a_machine_is_linux_or_a_mac_on_x86_64_or_aarch64() {
    assert_eq!(machine_of("Linux x86_64\n"), Ok(("linux", "x86_64")));
    assert_eq!(machine_of("Linux aarch64\n"), Ok(("linux", "aarch64")));
    assert_eq!(machine_of("Darwin arm64\n"), Ok(("macos", "aarch64")));
    assert_eq!(machine_of("Darwin x86_64\n"), Ok(("macos", "x86_64")));
    for bad in ["Linux riscv64", "Darwin", "FreeBSD amd64", "", "MINGW64_NT-10.0 x86_64"] {
        let why = machine_of(bad).unwrap_err();
        assert!(why.contains("Linux or a Mac"), "{why}");
    }
}

#[test]
fn the_program_of_a_node_is_named_for_its_system() {
    assert_eq!(program_name("linux", "aarch64"), "azci-aarch64-unknown-linux-musl");
    assert_eq!(program_name("macos", "aarch64"), "azci-aarch64-apple-darwin");
    assert_eq!(program_name("macos", "x86_64"), "azci-x86_64-apple-darwin");
}
