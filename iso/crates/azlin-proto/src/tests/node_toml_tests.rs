//! Unknown and broken keys, and the sections `[native]` and `[logs]`.

use super::*;

const SEED: &str = "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

fn with(more: &str) -> Result<NodeToml, ParseError> {
    NodeToml::parse(&format!(
        "node_id = 1\nseed = \"{SEED}\"\ncontrol_token = \"t\"\n{more}"
    ))
}

/// The owner's rule of 29 December: an unknown setting stops the start and names itself. Before, a
/// misspelt `admin_from` left the list empty and nobody heard of it.
#[test]
fn an_unknown_key_is_refused_by_its_name_in_every_section() {
    for section in [
        "",
        "[[net]]\niface = \"eth0\"\n",
        "[ports]\ns3 = 1\ncluster = 2\nadmin = 3\n",
        "[dev]\n",
        "[iroh]\n",
        "[tls]\n",
        "[firewall]\n",
        "[vswitch]\nvlan_id = 4000\naddress = \"10.42.0.1/24\"\n",
        "[map]\n",
        "[meta]\n",
        "[offsite]\n",
        "[memory]\n",
        "[native]\naddress = \"every\"\nport = 1\n",
        "[native]\naddress = \"every\"\nport = 1\n[native.anchors]\n",
        "[native]\naddress = \"every\"\nport = 1\n[[native.anchors.identity]]\ngroup = 0\nkey = \"AAAA\"\nfrom = 1\n",
        "[native]\naddress = \"every\"\nport = 1\n[[native.anchors.operator]]\nkey = \"AAAA\"\nfrom = 1\n",
        "[logs]\naddress = \"libsql://a\"\ntoken = \"t\"\n",
    ] {
        with(section).unwrap_or_else(|e| panic!("{section}: {e}"));
        let why = with(&format!("{section}admin_form = 1\n"))
            .expect_err(section)
            .to_string();
        assert!(why.contains("unknown field `admin_form`"), "{section}: {why}");
        assert!(why.contains("line "), "{section}: {why}");
    }
}

/// A token on a line of its own, with an `=` at its end from base64, is a key to the parser.
#[test]
fn a_token_in_the_place_of_a_key_is_not_repeated() {
    for token in [
        "c2VjcmV0LXNlZWQtYnl0ZXM",
        "3f9c2b7a5d1e4f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8",
        "sk-live-abc",
    ] {
        let why = with(&format!("{token} = 1\n")).unwrap_err().to_string();
        assert!(!why.contains(token), "{why}");
        assert!(why.contains("unknown field <value>"), "{why}");
    }
    assert_eq!(
        without_a_pasted_name("missing field `node_id`"),
        "missing field `node_id`"
    );
}

#[test]
fn the_door_has_an_address_a_port_and_keys_and_nothing_by_itself() {
    assert_eq!(with("").unwrap().native, None, "no section, no door");
    let native = with("[native]\naddress = \"every\"\nport = 12611\n")
        .unwrap()
        .native
        .unwrap();
    assert_eq!(native.address, ListenAddress::Every);
    assert_eq!(native.port, NATIVE_PORT);
    assert_eq!(native.anchors, AnchorsToml::default(), "it trusts nobody");
    assert!(with("[native]\naddress = \"every\"\n").is_err(), "no port");
    assert!(with("[native]\nport = 12611\n").is_err(), "no address");

    let only = with("[native]\naddress = \"2001:db8::1\"\nport = 0\n").unwrap();
    let ip = "2001:db8::1".parse().unwrap();
    assert_eq!(only.native.unwrap().address, ListenAddress::Only(ip));
    for (address, says) in [
        ("0.0.0.0", "`every`"),
        ("::", "`every`"),
        ("example.com", "IP address"),
        ("", "IP address"),
    ] {
        let why = with(&format!("[native]\naddress = \"{address}\"\nport = 1\n"))
            .unwrap_err()
            .to_string();
        assert!(why.contains(says), "{address}: {why}");
    }
}

#[test]
fn a_key_of_the_door_says_what_it_signs_and_when() {
    let text = "[native]\naddress = \"every\"\nport = 1\n\
        [[native.anchors.identity]]\ngroup = 2\nkey = \"AQID\"\nfrom = 1790000000\nuntil = 1800000000\n\
        [[native.anchors.payments]]\nkey = \"BAUG\"\nfrom = 1790000000\n";
    let node = with(text).unwrap();
    let anchors = &node.native.as_ref().unwrap().anchors;
    let [identity] = anchors.identity.as_slice() else {
        panic!("{anchors:?}")
    };
    assert_eq!(
        (identity.group, identity.key.as_bytes()),
        (2, &[1, 2, 3][..])
    );
    assert_eq!(identity.from.get(), 1_790_000_000);
    assert_eq!(
        identity.until.map(crate::units::UnixSecs::get),
        Some(1_800_000_000)
    );
    assert_eq!(anchors.payments[0].until, None);
    assert!(anchors.operator.is_empty());
    assert_eq!(
        NodeToml::parse(&node.to_toml()).unwrap().native,
        node.native
    );

    let key = |key: &str| {
        with(&format!(
            "[native]\naddress = \"every\"\nport = 1\n[[native.anchors.operator]]\nkey = \"{key}\"\nfrom = 1\n"
        ))
    };
    assert!(key("").is_err() && key("not base64!").is_err());
    let largest = crate::b64(&[7; ANCHOR_KEY_MAX]);
    assert!(key(&largest).is_ok());
    let larger = crate::b64(&vec![7; ANCHOR_KEY_MAX + 1]);
    assert!(key(&larger).is_err());
    let why = key(&crate::b64(&vec![7; 1 << 20])).unwrap_err().to_string();
    assert!(why.len() < 300, "{why}");
}

#[test]
fn the_token_of_the_log_is_written_to_the_file_and_shown_nowhere() {
    let token = "token-of-the-log-never-shown";
    let node = with(&format!(
        "[logs]\naddress = \"libsql://logs.example\"\ntoken = \"{token}\"\n"
    ))
    .unwrap();
    assert!(!format!("{node:?}").contains(token));
    let back = NodeToml::parse(&node.to_toml()).unwrap();
    assert_eq!(back.logs, node.logs);
    assert_eq!(back.logs.unwrap().token.expose(), token);
}

#[test]
fn the_log_level_has_five_words() {
    assert_eq!(with("").unwrap().log_level, LogLevel::Info);
    for (word, level) in [
        ("error", LogLevel::Error),
        ("warn", LogLevel::Warn),
        ("info", LogLevel::Info),
        ("debug", LogLevel::Debug),
        ("trace", LogLevel::Trace),
    ] {
        let node = with(&format!("log_level = \"{word}\"\n")).unwrap();
        assert_eq!(node.log_level, level);
        assert_eq!(NodeToml::parse(&node.to_toml()).unwrap().log_level, level);
    }
    assert!(with("log_level = \"verbose\"\n").is_err());
}

#[test]
fn a_change_is_carried_into_the_node_toml_of_another_release() {
    let before = "control_token = \"a\"\nlog_level = \"info\"\n[firewall]\nenabled = true\n[vswitch]\nvlan_id = 4000\n";
    let after = "control_token = \"b\"\nlog_level = \"debug\"\n[firewall]\nenabled = false\nadmin_from = [\"198.51.100.7/32\"]\n";
    let other = "control_token = \"a\"\nof_that_release = 1\n[firewall]\nenabled = true\n[vswitch]\nvlan_id = 4000\n";
    let made = carry_over(other, before, after).unwrap();
    let got: toml::Table = made.text.parse().unwrap();
    let want: toml::Table =
        "control_token = \"b\"\nof_that_release = 1\n[firewall]\nenabled = false\n"
            .parse()
            .unwrap();
    assert_eq!(got, want);
    let mut left_out = made.left_out;
    left_out.sort();
    assert_eq!(left_out, ["firewall.admin_from", "log_level"]);
    assert_eq!(carry_over(other, before, before).unwrap().left_out, [""; 0]);
    let why = carry_over("control_token = \"secret", before, after).unwrap_err();
    assert!(!why.contains("secret"), "{why}");
}

/// init says at a boot where a change by hand stands that does not count. It names the names and no value.
#[test]
fn the_names_that_differ_are_said_without_their_values() {
    let text = "control_token = \"secret-a\"\nnode_id = 1\n[firewall]\nenabled = true\nadmin_from = [\"198.51.100.7/32\"]\n[vswitch]\nvlan_id = 4000\n";
    let other =
        "control_token = \"secret-b\"\nnode_id = 1\nof_other = 1\n[firewall]\nenabled = true\n";
    let mut names = names_that_differ(text, other).unwrap();
    names.sort();
    assert_eq!(names, ["control_token", "firewall.admin_from", "vswitch"]);
    // what only the other one has is not said
    assert_eq!(
        names_that_differ(other, text).unwrap(),
        ["control_token", "of_other"]
    );
    assert_eq!(names_that_differ(text, text).unwrap(), [""; 0]);

    let pasted = "\"eyJhbGciOi.Secret-Part\" = 1\n[firewall]\n\"Another.Secret\" = 1\n";
    let mut names = names_that_differ(pasted, "[firewall]\nenabled = true\n").unwrap();
    names.sort();
    assert_eq!(names, ["<value>", "firewall.<value>"]);
    let why = names_that_differ("control_token = \"secret", other).unwrap_err();
    assert!(!why.contains("secret"), "{why}");
}

/// The name of the root key decides whose maps count, so a text that is almost one stops the start: one digit short, capital letters, an
/// empty text, and the keys that stood here before. A good one is written back as it was read.
#[test]
fn the_root_of_the_map_is_a_whole_name_or_none() {
    let name = "0a".repeat(48);
    let toml = with(&format!("[map]\nroot = \"{name}\"\n")).unwrap();
    let root = toml.map.root.expect("a root");
    assert_eq!(root.to_string(), name);
    let again = NodeToml::parse(&toml.to_toml()).unwrap();
    assert_eq!(again.map.root, Some(root));
    let none = with("[map]\n").unwrap();
    assert_eq!(none.map.root, None);
    let text = none.to_toml();
    let written: toml::Table = text.parse().unwrap();
    let map = written.get("map").and_then(toml::Value::as_table);
    assert!(!map.is_some_and(|map| map.contains_key("root")), "{text}");
    for wrong in [&name[1..], &name.to_uppercase(), ""] {
        assert!(
            with(&format!("[map]\nroot = \"{wrong}\"\n")).is_err(),
            "{wrong}"
        );
    }
    assert!(with("[map]\nkeys = [\"g0:AAAA\"]\n").is_err());
}
