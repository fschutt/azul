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
