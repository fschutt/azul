//! The local stack names the ways it differs from production (REVIEW28 X-AR4-9, X-AR4-13; ARCH28
//! RF29): what it changes in a node's node.toml outside `[dev]`, the flags and variables it starts
//! the nodes with, and its own rows. A result obtained here was obtained under them.

use azlin_proto::node_toml::NodeToml;

use super::*;

const SEED: &str = "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

/// A node.toml as a production node has it: TLS on the S3 port, nothing of the dev stack.
fn production() -> NodeToml {
    NodeToml::parse(&format!(
        "node_id = 1\nseed = \"{SEED}\"\ncontrol_token = \"t\"\n[tls]\nenabled = true\n"
    ))
    .unwrap()
}

/// X-AR4-9: the dev node had seven more overrides outside `[dev]` (ntp off, bind, the iroh port
/// and relay, the mock ACME root, the firewall off) that no record named. A process node of the
/// stack sets these, each a row of the table, and the node's record lists them.
#[test]
fn x_ar4_9_a_process_node_of_the_stack_records_what_it_overrides_outside_dev() {
    assert!(
        shape_of(&production()).is_empty(),
        "the baseline is production"
    );
    let mut toml = production();
    apply_stack_overrides(
        &mut toml,
        false,
        Some("http://127.0.0.1:3340"),
        Some("-----BEGIN CERTIFICATE-----".to_string()),
    );
    assert_eq!(
        shape_of(&toml),
        [
            "bind",
            "iroh-port-0",
            "iroh-lookup-none",
            "firewall-off",
            "acme-mock-root"
        ],
        "in the table's order"
    );
    // without a local relay and a mock CA, those two rows are not set
    let mut plain = production();
    apply_stack_overrides(&mut plain, false, None, None);
    assert_eq!(shape_of(&plain), ["bind", "iroh-port-0", "firewall-off"]);
    // an empty relay is none
    let mut empty = production();
    apply_stack_overrides(&mut empty, false, Some(""), None);
    assert_eq!(shape_of(&empty), shape_of(&plain));
}

/// A QEMU machine keeps the host's clock and has virtual disks, and keeps the fleet's iroh port;
/// the local relay reaches it at the slirp address.
#[test]
fn x_ar4_9_a_vm_node_of_the_stack_records_its_own_overrides() {
    let mut toml = production();
    apply_stack_overrides(&mut toml, true, Some("http://127.0.0.1:3340"), None);
    assert_eq!(
        shape_of(&toml),
        [
            "dev-virtual-disks",
            "dev-peer-ports",
            "ntp-off",
            "iroh-lookup-none",
            "firewall-off"
        ]
    );
    assert_eq!(toml.iroh.relays, [guest_url("http://127.0.0.1:3340", true)]);
    assert!(
        toml.iroh.relays[0].contains(super::super::vm::SLIRP_HOST),
        "{:?}",
        toml.iroh.relays
    );
    assert_eq!(toml.iroh.port, None, "a VM keeps the fleet's fixed port");
    // the second node and the fault proxy in front of it, as a VM finds them
    for at in [port(17001) + 1, port(PROXY_BASE_PORT) + 1] {
        assert!(toml.dev.peer_ports.contains(&at), "{at}");
    }
    assert_eq!(toml.bind, None);
}

/// Two processes of one computer need two ports, and a client finds a node again after its restart only
/// when the port is the same. A VM listens where a server does, and no port of this computer leads there.
#[test]
fn each_process_node_has_its_own_udp_port_on_this_computer_and_a_vm_the_servers() {
    let first = port(crate::localcfg::NODE_NATIVE_PORT);
    for idx in [0, 1, 11] {
        let (native, here) = native_of(false, idx);
        assert_eq!(here, Some(first + idx));
        assert_eq!(
            native.port,
            first + idx,
            "never 0: the system would pick one"
        );
        let ListenAddress::Only(address) = native.address else {
            panic!("it listens on every address of the computer");
        };
        assert!(address.is_loopback(), "{address}");
    }
    let (native, here) = native_of(true, 1);
    assert_eq!(native.address, ListenAddress::Every);
    assert_eq!(native.port, azlin_proto::node_toml::NATIVE_PORT);
    assert_eq!(here, None);
}

/// The keys that a node trusts reach its node.toml before it starts, and the root of the map too. Nothing
/// else there changes. A node without the door gets no keys for it.
#[test]
fn the_keys_a_node_trusts_are_in_its_node_toml_before_it_starts() {
    use azlin_proto::node_toml::{AnchorKey, IdentityAnchor};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("node.toml");
    let read = || NodeToml::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let trusted = |byte: u8| DevJson {
        native_anchors: AnchorsToml {
            identity: vec![IdentityAnchor {
                group: 0,
                key: AnchorKey::new(vec![byte; 32]).unwrap(),
                from: azlin_proto::units::UnixSecs::new(1_790_000_000),
                until: None,
            }],
            ..AnchorsToml::default()
        },
        map_root: Some(RootId::from_bytes([byte; 48])),
        ..DevJson::default()
    };
    let mut with_a_door = production();
    with_a_door.native = Some(native_of(false, 0).0);
    std::fs::write(&path, with_a_door.to_toml()).unwrap();
    for dev in [trusted(1), trusted(2), DevJson::default()] {
        let size = Some(azlin_proto::units::ByteSize::gib(1));
        before_the_start(&path, &dev, size).unwrap();
        let mut expected = with_a_door.clone();
        expected.dev.disk_total_bytes = size;
        expected.native.as_mut().unwrap().anchors = dev.native_anchors;
        expected.map.root = dev.map_root;
        assert_eq!(read().to_toml(), expected.to_toml());
    }
    std::fs::write(&path, production().to_toml()).unwrap();
    before_the_start(&path, &trusted(1), None).unwrap();
    assert_eq!(read().native, None, "no door was opened by the way");
}

/// X-AR4-13: the control plane's engine and the dev Intervals are the stack's, no node reports
/// them, and no flag named them: every dev.json lists them, and the flags and variables the nodes
/// were started with join the node.toml's rows in the table's order.
#[test]
fn x_ar4_13_the_environment_names_the_rows_no_node_can_report() {
    let bare = DevJson::default();
    assert_eq!(
        bare.shape(),
        ["intervals-dev", "control-plane-engine"],
        "an environment without nodes still runs the dev engine"
    );
    let dev = DevJson {
        fast_raft: true,
        extra_node_args: vec!["--max-volume-bytes".into(), "4096".into()],
        disk_bytes: Some(1 << 30),
        nodes: vec![
            DevNode {
                name: "n1".into(),
                shape: vec!["bind".into(), "firewall-off".into()],
                ..Default::default()
            },
            DevNode {
                name: "n2".into(),
                shape: vec!["firewall-off".into(), "dev-poll-interval".into()],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    assert_eq!(
        dev.shape(),
        [
            "dev-poll-interval",
            "dev-disk-total",
            "bind",
            "firewall-off",
            "arg-fast-raft",
            "arg-max-volume-bytes",
            "intervals-dev",
            "control-plane-engine"
        ],
        "the union of the nodes' rows, the started-with rows and the stack's, each once, in the table's order"
    );
    // every id it names is a row of the table
    for id in dev.shape() {
        assert!(
            azlin_proto::shape::OVERRIDES.iter().any(|o| o.id == id),
            "{id}"
        );
    }
}

/// A node's record is part of dev.json; a dev.json from before the field reads, and a node with no
/// override writes none.
#[test]
fn x_ar4_9_the_record_is_part_of_dev_json_and_old_files_read() {
    let node = DevNode {
        name: "n1".into(),
        shape: vec!["bind".into()],
        ..Default::default()
    };
    let back: DevNode = serde_json::from_str(&serde_json::to_string(&node).unwrap()).unwrap();
    assert_eq!(back.shape, ["bind"]);
    let without = serde_json::to_value(DevNode::default()).unwrap();
    assert!(without.get("shape").is_none(), "{without}");
    let old: DevNode = serde_json::from_value(without).unwrap();
    assert!(old.shape.is_empty());
}
