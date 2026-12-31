//! The rules for outgoing packets. The first tests walk the rules with a packet, the last one sends real
//! packets on a real kernel.

use super::door_test::{walk, with_door};
use super::tests::{node, on};
use super::*;
use crate::init::supervisor::DOOR_UID;
use azlin_proto::node_toml::{LogsToml, NATIVE_PORT};

const PEER: [u8; 4] = [203, 0, 113, 11];
const STRANGER: [u8; 4] = [8, 8, 4, 4];
/// The state of a packet that belongs to no conversation.
const NEW: u32 = 8;

/// A packet that leaves the node over IPv4.
#[derive(Clone, Copy)]
struct Packet {
    /// The user of its socket; none: it comes from the kernel itself.
    uid: Option<u32>,
    protocol: u8,
    from_port: u16,
    to: [u8; 4],
    to_port: u16,
    interface: u32,
    state: u32,
}

fn packet(uid: u32, protocol: u8, to: [u8; 4], to_port: u16) -> Packet {
    Packet {
        uid: Some(uid),
        protocol,
        from_port: 50_000,
        to,
        to_port,
        interface: 2,
        state: NEW,
    }
}

fn lets_out(plan: &Plan, packet: Packet) -> bool {
    walk(&rules_out(plan), &plan.peers, &|step| {
        Some(match step {
            Expr::Meta(META_OIF) => packet.interface.to_ne_bytes().to_vec(),
            Expr::Meta(META_SKUID) => packet.uid?.to_ne_bytes().to_vec(),
            Expr::Meta(META_NFPROTO) => vec![NFPROTO_IPV4],
            Expr::Meta(META_L4PROTO) => vec![packet.protocol],
            Expr::Ct(_) => packet.state.to_ne_bytes().to_vec(),
            Expr::Payload {
                base: PAYLOAD_NETWORK,
                offset: 16,
                len: 4,
            } => packet.to.to_vec(),
            Expr::Payload {
                base: PAYLOAD_TRANSPORT,
                offset: 0,
                len: 2,
            } => packet.from_port.to_be_bytes().to_vec(),
            Expr::Payload {
                base: PAYLOAD_TRANSPORT,
                offset: 2,
                len: 2,
            } => packet.to_port.to_be_bytes().to_vec(),
            other => panic!("a rule asks for {other:?}"),
        })
    })
}

/// The ports of `protocol` that `uid` reaches at the address `to`.
fn reached(plan: &Plan, uid: u32, protocol: u8, to: [u8; 4]) -> Vec<u16> {
    (1..=u16::MAX)
        .filter(|port| lets_out(plan, packet(uid, protocol, to, *port)))
        .collect()
}

fn logs_at(address: &str) -> Option<LogsToml> {
    Some(LogsToml {
        address: address.into(),
        token: "of the log".into(),
    })
}

fn with_a_door() -> Plan {
    let node = NodeToml {
        logs: logs_at("libsql://logs.example.net"),
        ..with_door(NATIVE_PORT)
    };
    plan_for(&node, true)
}

#[test]
fn a_program_cannot_send_where_it_has_no_business() {
    let plan = with_a_door();
    // the log shipper: its database and names, and no other node
    for to in [STRANGER, PEER] {
        assert_eq!(reached(&plan, LOGSHIP_UID, IPPROTO_TCP, to), [53, 443]);
        assert_eq!(reached(&plan, LOGSHIP_UID, IPPROTO_UDP, to), [53]);
    }
    // the store: the cluster port at the peers alone (9000 is the plain S3 port in node.toml)
    let anywhere = [53, 443, 853, 9000];
    assert_eq!(reached(&plan, S3D_UID, IPPROTO_TCP, STRANGER), anywhere);
    let at_a_peer = [53, 443, 853, 7000, 9000];
    assert_eq!(reached(&plan, S3D_UID, IPPROTO_TCP, PEER), at_a_peer);
    assert_eq!(reached(&plan, S3D_UID, IPPROTO_UDP, PEER), [53, 5319]);
    // init: names, an address and the time
    assert_eq!(reached(&plan, ROOT, IPPROTO_TCP, PEER), [53]);
    assert_eq!(reached(&plan, ROOT, IPPROTO_UDP, STRANGER), [53, 67, 123]);
    // the program that has the token of the control database: the database and names
    for to in [STRANGER, PEER] {
        assert_eq!(reached(&plan, ROWS_UID, IPPROTO_TCP, to), [53, 443, 853]);
        assert_eq!(reached(&plan, ROWS_UID, IPPROTO_UDP, to), [53]);
    }
    // the door from a socket of its own, the keys, the disks, and a copy for which there is no target
    for uid in [DOOR_UID, 1003, crate::init::disk_program::USER, COPY_UID] {
        for protocol in [IPPROTO_TCP, IPPROTO_UDP] {
            assert!(reached(&plan, uid, protocol, PEER).is_empty(), "{uid}");
        }
    }
}

#[test]
fn a_quic_server_sends_to_the_ports_of_clients_and_to_no_service() {
    let plan = with_a_door();
    // the sockets of the door are init's for the kernel, that of iroh is the store's
    for (owner, other, port) in [(ROOT, S3D_UID, NATIVE_PORT), (S3D_UID, ROOT, 7001)] {
        let from = |uid: u32, to_port: u16| {
            let packet = Packet {
                from_port: port,
                ..packet(uid, IPPROTO_UDP, STRANGER, to_port)
            };
            lets_out(&plan, packet)
        };
        assert!(from(owner, 1024) && from(owner, 40_000) && from(owner, u16::MAX));
        assert!(!from(owner, 123) && !from(owner, 443) && !from(owner, 1023));
        assert!(!from(other, 40_000) && !from(LOGSHIP_UID, 40_000));
    }
}

/// init may ask for names and for the time. `azinit door` holds sockets that init made, and may not do it
/// with those.
#[test]
fn the_sockets_of_the_door_do_not_send_what_init_may_send() {
    let plan = with_a_door();
    for to_port in [53, 67, 123] {
        let by_init = packet(ROOT, IPPROTO_UDP, STRANGER, to_port);
        let through_the_door = Packet {
            from_port: NATIVE_PORT,
            ..by_init
        };
        assert!(lets_out(&plan, by_init));
        assert!(!lets_out(&plan, through_the_door), "{to_port}");
    }
}

#[test]
fn answers_the_loopback_and_the_packets_of_the_kernel_go_out() {
    let plan = with_a_door();
    let shut = packet(LOGSHIP_UID, IPPROTO_TCP, STRANGER, 9999);
    assert!(!lets_out(&plan, shut));
    // 2: established, 4: related
    for state in [2, 4] {
        assert!(lets_out(&plan, Packet { state, ..shut }));
    }
    assert!(lets_out(
        &plan,
        Packet {
            interface: 1,
            ..shut
        }
    ));
    let of_the_kernel = |protocol: u8| Packet {
        uid: None,
        protocol,
        ..shut
    };
    assert!(lets_out(&plan, of_the_kernel(IPPROTO_ICMP)));
    assert!(lets_out(&plan, of_the_kernel(IPPROTO_ICMPV6)));
    assert!(!lets_out(&plan, of_the_kernel(IPPROTO_TCP)));
}

/// Each program gets the ports of its own addresses in node.toml.
#[test]
fn the_ports_of_the_services_come_from_node_toml() {
    let mut node = node(on());
    node.dns = vec!["10.0.0.1:5353".into(), "tls://10.0.0.1:8853".into()];
    node.control_url = Some("libsql://c.example.net:8081".into());
    node.offsite.url = Some("https://dav.example.net:8444/x/".into());
    node.logs = logs_at("libsql://logs.example.net:8443");
    let plan = plan_for(&node, true);
    let tcp = |uid| reached(&plan, uid, IPPROTO_TCP, STRANGER);
    assert_eq!(tcp(LOGSHIP_UID), [53, 8443]);
    let store = tcp(S3D_UID);
    assert!(store.contains(&8853), "{store:?}");
    // what the programs beside it ask, the store may not
    for port in [8443, 8444, 8081] {
        assert!(!store.contains(&port), "{port} in {store:?}");
    }
    // the password of the target is with one program, the token of the control database with another
    assert_eq!(tcp(COPY_UID), [53, 443, 853, 5353, 8444, 8853]);
    // a build for servers has the address of its database built in, and takes none from node.toml
    let mut rows = vec![53, 443, 853, 5353, 8853];
    if cfg!(feature = "dev") {
        rows.insert(4, 8081);
    }
    assert_eq!(tcp(ROWS_UID), rows);
    // the signed time servers are asked by the store alone
    assert_eq!(
        reached(&plan, S3D_UID, IPPROTO_UDP, STRANGER),
        [53, 5319, 5353]
    );
    for uid in [ROWS_UID, COPY_UID] {
        assert_eq!(reached(&plan, uid, IPPROTO_UDP, STRANGER), [53, 5353]);
    }
}

/// The log shipper reads the text of node.toml, the firewall the values: both have to find the same
/// database.
#[test]
fn the_firewall_and_the_log_shipper_name_the_same_database() {
    let text = |logs: &str| {
        format!(
            "node_id = 3\nseed = \"base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\ncontrol_token = \"t\"\ncontrol_url = \"libsql://c.example.net:8081\"\n{logs}"
        )
    };
    let own = "[logs]\naddress = \"libsql://logs.example.net:8443\"\ntoken = ";
    for logs in [
        String::new(),
        format!("{own}\"x\"\n"),
        format!("{own}\"\"\n"),
    ] {
        let text = text(&logs);
        let node = NodeToml::parse(&text).expect("the node.toml of the test reads");
        let theirs = crate::init::logship::settings_of(&text).expect("it has a token");
        assert_eq!(log_settings(&node).database, theirs.database, "{logs}");
    }
}

#[test]
fn an_address_that_does_not_read_shuts_the_program_in_and_is_named() {
    let mut node = node(on());
    node.offsite.url = Some("https://dav.example.net:port/".into());
    let plan = plan_for(&node, true);
    assert!(reached(&plan, COPY_UID, IPPROTO_TCP, PEER).is_empty());
    for uid in [S3D_UID, ROWS_UID] {
        assert!(!reached(&plan, uid, IPPROTO_TCP, PEER).is_empty(), "{uid}");
    }
    let said = plan.warnings.iter().filter(|w| w.contains("[offsite] url"));
    assert_eq!(said.count(), 1, "{:?}", plan.warnings);
}

/// A log database that answers at the port of the servers among themselves: the rule for that port lets only peers through. The operator
/// reads why nothing comes there.
#[test]
fn a_service_at_the_port_of_the_servers_is_named() {
    let mut node = node(on());
    let port = node.ports.cluster;
    node.logs = logs_at(&format!("libsql://logs.example.net:{port}"));
    let plan = plan_for(&node, true);
    let there = |to| reached(&plan, LOGSHIP_UID, IPPROTO_TCP, to).contains(&port);
    assert!(there(PEER) && !there(STRANGER));
    let named = |plan: &Plan| {
        let said = plan.warnings.iter();
        said.filter(|w| w.contains("the port of the servers among themselves"))
            .count()
    };
    assert_eq!(named(&plan), 1, "{:?}", plan.warnings);
    node.logs = logs_at("libsql://logs.example.net:8443");
    assert_eq!(named(&plan_for(&node, true)), 0);
}

/// Sends one datagram from `from_port` (0: any) to `to_port` of a computer that is not there, and says whether the
/// kernel took it. The firewall's refusal is "not permitted".
#[cfg(feature = "dev")]
fn goes_out(socket: &std::net::UdpSocket, to_port: u16) -> bool {
    match socket.send_to(b"x", (Ipv4Addr::new(203, 0, 113, 99), to_port)) {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => false,
        Err(e) => panic!("port {to_port}: {e}"),
    }
}

/// The hostile act, on a real kernel: the store's user holds a socket of init's and one of its own, and
/// tries services it has no business with. Needs root and a network namespace, like
/// `the_ruleset_is_accepted_by_a_real_kernel`.
#[cfg(feature = "dev")]
#[test]
#[allow(deprecated)]
fn a_real_kernel_stops_what_the_store_may_not_send() {
    use super::super::{net, nl};
    use std::net::UdpSocket;
    const TEST: &str = "a_real_kernel_stops_what_the_store_may_not_send";
    const REQUIRE: &str = "AZLIN_REQUIRE_NETNS";
    let skip = |why: &str| crate::util::skipped(TEST, REQUIRE, why);
    if !rustix::process::geteuid().is_root() {
        return skip("it needs root for a network namespace");
    }
    // rustix marks the safe `unshare` deprecated because FILES is unsafe; NEWNET is not
    if let Err(e) = rustix::thread::unshare(rustix::thread::UnshareFlags::NEWNET) {
        return skip(&format!("no network namespace here ({e})"));
    }
    // a network card that throws everything away: RTM_NEWLINK with IFLA_IFNAME, IFLA_LINKINFO, IFLA_INFO_KIND
    let card = nl::Msg::new(16, nl::F_REQUEST | nl::F_ACK | nl::F_CREATE, 1)
        .raw(&[0; 16])
        .str(3, "card0")
        .begin(18)
        .str(1, "dummy")
        .end()
        .finish();
    let made = nl::Socket::open(None).and_then(|s| s.transact(&card, &[1]));
    if !matches!(made, Ok(nl::Reply::Acked)) {
        return skip(&format!(
            "the kernel makes no network card of the kind dummy: {made:?}"
        ));
    }
    net::set_addr4("card0", Ipv4Addr::new(203, 0, 113, 10), 24).unwrap();
    net::link_up("card0").unwrap();
    let door = UdpSocket::bind(("0.0.0.0", NATIVE_PORT)).unwrap();
    let of_init = UdpSocket::bind("0.0.0.0:0").unwrap();
    assert!(goes_out(&of_init, 9999), "without the rules it goes out");

    let (batch, acks) = ruleset_batch(&with_a_door(), 100);
    Kernel.send(&batch, &acks).expect("the ruleset");

    assert!(goes_out(&of_init, 123) && !goes_out(&of_init, 9999));
    assert!(goes_out(&door, 40_000) && !goes_out(&door, 123));
    // from here on this thread is the store
    rustix::thread::set_thread_uid(rustix::process::Uid::from_raw(S3D_UID)).unwrap();
    let of_the_store = UdpSocket::bind("0.0.0.0:0").unwrap();
    assert!(goes_out(&of_the_store, 53));
    assert!(!goes_out(&of_the_store, 123) && !goes_out(&of_the_store, 40_000));
    assert!(goes_out(&door, 40_000) && !goes_out(&door, 123));
}
