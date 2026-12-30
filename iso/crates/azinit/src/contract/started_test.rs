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
        ..Handed::default()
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

fn door() -> DoorSettings {
    DoorSettings {
        node_id: 7,
        memory: 64 << 20,
    }
}

/// The program that reads what strangers send holds nothing they could take.
#[test]
fn the_door_is_told_its_number_and_its_memory() {
    let text = String::from_utf8(settings_text(&door()).unwrap()).unwrap();
    assert_eq!(text, "{\"node_id\":7,\"memory\":67108864}");
    let read: DoorSettings = read_settings(text.as_bytes()).unwrap();
    assert_eq!(read, door());
}

/// Both must be with others: one of the two alone still needs the store to ask the database or to copy by itself.
#[test]
fn the_store_has_no_token_when_others_ask_and_copy_for_it() {
    let mut node = node();
    node.offsite.url = Some("https://dav.example/azlin/".into());
    node.offsite.user = Some("name-at-the-provider".into());
    node.offsite.password = Some("password-of-the-provider".into());
    node.offsite.key = Some("key-that-seals-the-copy".into());
    let text = |node: &NodeToml, lines: &[LineName]| {
        let settings = StoreSettings::of(node, &[]).with(lines);
        String::from_utf8(settings_text(&settings).unwrap()).unwrap()
    };
    let secrets = [
        "token-of-the-node",
        "name-at-the-provider",
        "password-of-the-provider",
    ];
    for lines in [&[][..], &[LineName::Rows], &[LineName::Copies]] {
        let text = text(&node, lines);
        assert!(secrets.iter().all(|s| text.contains(s)), "{lines:?}");
    }
    let without = text(&node, &[LineName::Rows, LineName::Copies]);
    assert!(!secrets.iter().any(|s| without.contains(s)), "{without}");
    assert!(without.contains("key-that-seals-the-copy"));
    // a server without a copy needs no program that copies
    node.offsite.url = None;
    let without = text(&node, &[LineName::Rows]);
    assert!(!secrets.iter().any(|s| without.contains(s)), "{without}");
}

#[cfg(unix)]
mod lines {
    use std::os::unix::net::UnixDatagram;

    use super::*;

    fn given(names: &[LineName]) -> Lines {
        let mut lines = Lines::default();
        for name in names {
            lines.put(*name, UnixDatagram::unbound().unwrap().into());
        }
        lines
    }

    #[test]
    fn a_program_starts_with_the_lines_it_works_with_and_with_no_other() {
        let handed = |many: usize, names: &[LineName]| Handed {
            native: std::iter::repeat_with(|| UdpSocket::bind("127.0.0.1:0").unwrap())
                .take(many)
                .collect(),
            lines: given(names),
        };
        let both = [LineName::Connections, LineName::Proofs];
        let turned = [LineName::Proofs, LineName::Connections];
        assert_eq!(door().check(&handed(2, &both)), Ok(()));
        assert_eq!(door().check(&handed(2, &turned)), Ok(()));
        for wrong in [
            &[][..],
            &both[..1],
            &[LineName::Connections; 2],
            &[LineName::Connections, LineName::Proofs, LineName::Rows],
        ] {
            assert!(door().check(&handed(2, wrong)).is_err(), "{wrong:?}");
        }
        assert!(door().check(&handed(0, &both)).is_err());

        // the store beside a door has the lines, and no socket of the door
        let store = StoreSettings::of(&node(), &[]).with(&both);
        assert_eq!(store.check(&handed(0, &both)), Ok(()));
        assert!(store.check(&handed(1, &both)).is_err());
        assert!(store.check(&handed(0, &[])).is_err());
        assert!(logs().check(&handed(0, &both)).is_err());
    }

    #[test]
    fn an_end_is_taken_once() {
        let mut lines = given(&[LineName::Rows, LineName::Copies]);
        assert_eq!(lines.names(), [LineName::Rows, LineName::Copies]);
        assert!(lines.take(LineName::Rows).is_some());
        assert!(lines.take(LineName::Rows).is_none());
        assert_eq!(lines.names(), [LineName::Copies]);
    }

    /// Two programs with the same end would both ask, and nobody would answer.
    #[test]
    fn the_two_programs_of_a_line_have_different_ends_of_it() {
        let mut node = node();
        node.offsite.url = Some("https://dav.example/azlin/".into());
        let store = StoreSettings::of(&node, &[]).with(&LineName::ALL);
        let mut others = door().lines();
        others.extend(RowsSettings::of(&node).lines());
        others.extend(CopySettings::of(&node).unwrap().lines());
        others.sort_by_key(|(name, _)| *name);
        for ((name, side), (of_store, other)) in others.into_iter().zip(store.lines()) {
            assert_eq!(name, of_store);
            assert_ne!(side, other, "{name:?}");
        }
    }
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
