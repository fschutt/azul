use azlin_proto::node_toml::{ListenAddress, LogsToml, NativeToml};

use super::*;
use crate::contract::exit::{code_of, EX_CONFIG};

const SEED: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";

fn node() -> NodeToml {
    let mut node = NodeToml::parse(&format!(
        "node_id = 7\nseed = \"base64:{SEED}\"\ncontrol_token = \"token-of-the-node\"\n"
    ))
    .expect("a small node.toml");
    node.native = Some(NativeToml {
        address: ListenAddress::Every,
        port: 0,
        anchors: Default::default(),
    });
    node.logs = Some(LogsToml {
        address: "libsql://logs.example".into(),
        token: "token-of-the-log".into(),
    });
    node
}

fn logs() -> LogSettings {
    LogSettings {
        node_id: 7,
        database: LogDatabase::Own {
            address: "libsql://logs.example".into(),
            token: "token-of-the-log".into(),
        },
        control_roots: vec![],
    }
}

/// S0208: before, both programs read one file with all secrets of the node.
#[test]
fn each_program_gets_its_own_secrets_and_none_of_the_other() {
    let store = settings_text(&StoreSettings::of(&node(), &["/data/azlin-data0".into()])).unwrap();
    let store = String::from_utf8(store).unwrap();
    assert!(store.contains(SEED) && store.contains("token-of-the-node"));
    assert!(!store.contains("token-of-the-log"));
    let shipper = String::from_utf8(settings_text(&logs()).unwrap()).unwrap();
    assert!(shipper.contains("token-of-the-log"));
    assert!(!shipper.contains(SEED) && !shipper.contains("token-of-the-node"));
}

#[test]
fn what_init_writes_the_program_reads() {
    let written = StoreSettings::of(&node(), &["/data/azlin-data0".into()]);
    let read: StoreSettings = read_settings(settings_text(&written).unwrap().as_slice()).unwrap();
    assert_eq!(read.node.to_toml(), written.node.to_toml());
    assert_eq!(read.data_dirs, [PathBuf::from("/data/azlin-data0")]);
    let read: LogSettings = read_settings(settings_text(&logs()).unwrap().as_slice()).unwrap();
    assert_eq!(read, logs());
}

/// The owner's rule: an unknown or broken setting stops the start, with its name.
#[test]
fn an_unknown_setting_stops_the_start() {
    let good = String::from_utf8(settings_text(&StoreSettings::of(&node(), &[])).unwrap()).unwrap();
    let with = |more: &str| good.replacen("{\"node_id\"", &format!("{{{more},\"node_id\""), 1);
    for (text, named) in [
        (with("\"admin_form\":[]"), "admin_form"),
        (good.replace("\"data_dirs\"", "\"data_dir\""), "data_dir"),
        ("{}".to_string(), "node"),
        (String::new(), "EOF"),
        ("x".repeat(SETTINGS_MAX + 1), "more than"),
    ] {
        let why = read_settings::<StoreSettings>(text.as_bytes()).unwrap_err();
        assert_eq!(code_of(&why), EX_CONFIG, "{why:#}");
        assert!(why.to_string().contains(named), "{named}: {why:#}");
        assert!(!why.to_string().contains(SEED), "{why:#}");
    }
    // a token in the place of a name is not repeated
    let why = read_settings::<StoreSettings>(with("\"eyJhbGciOiJF\":1").as_bytes()).unwrap_err();
    assert!(!why.to_string().contains("eyJhbGciOiJF"), "{why:#}");
}

#[test]
fn a_socket_nobody_asked_for_and_one_that_is_missing_are_faults() {
    let socket = || Handed {
        native: vec![UdpSocket::bind("127.0.0.1:0").unwrap()],
    };
    let none = Handed::default;
    let with_a_door = StoreSettings::of(&node(), &[]);
    let mut without = with_a_door.clone();
    without.node.native = None;
    assert!(with_a_door.check(&socket()).is_ok());
    assert!(with_a_door.check(&none()).is_err());
    assert!(without.check(&none()).is_ok());
    assert!(without.check(&socket()).is_err());
    assert!(logs().check(&none()).is_ok());
    assert!(logs().check(&socket()).is_err());
}

#[test]
fn settings_that_do_not_fit_into_the_pipe_are_refused() {
    let mut node = node();
    node.tls.extra_roots = vec!["x".repeat(SETTINGS_MAX)];
    let why = settings_text(&StoreSettings::of(&node, &[])).unwrap_err();
    assert!(why.contains("at most 65536"), "{why}");
}

/// The disks come at the start, and a server can get more of them later.
#[test]
fn a_node_toml_fits_only_with_room_for_the_names_of_all_disks() {
    assert_eq!(fits(&node()), Ok(()));
    let mut large = node();
    let small = settings_text(&StoreSettings::of(&large, &[])).unwrap();
    // the names of 100 disks take 2 KB, and 1 KB is left
    large.tls.extra_roots = vec!["x".repeat(SETTINGS_MAX - small.len() - 1024)];
    assert!(settings_text(&StoreSettings::of(&large, &[])).is_ok());
    let why = fits(&large).unwrap_err();
    assert!(why.contains("at most 65536"), "{why}");
}
