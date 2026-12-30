//! The door for `azlin/1` in the firewall. The rules are walked with a packet here, as the kernel does it, so a test says what
//! happens to a packet and not how a rule is spelled.

use super::tests::{node, on};
use super::*;
use azlin_proto::node_toml::{AnchorsToml, ListenAddress, NativeToml, NATIVE_PORT};

/// The first packet of a connection that a stranger opens over IPv4.
#[derive(Clone, Copy)]
struct Packet {
    protocol: u8,
    from: [u8; 4],
    to_port: u16,
}

/// The first bytes of what `Expr::Payload` reads out of `packet`.
fn bytes_of(packet: &Packet, base: u32, offset: u32) -> Vec<u8> {
    match (base, offset) {
        (PAYLOAD_NETWORK, 12) => packet.from.to_vec(),
        (PAYLOAD_TRANSPORT, 0) => 50_000u16.to_be_bytes().to_vec(),
        (PAYLOAD_TRANSPORT, 2) => packet.to_port.to_be_bytes().to_vec(),
        other => panic!("a rule reads {other:?}, which this packet does not have"),
    }
}

/// Whether the chain lets `packet` in: the first rule that matches decides, and the chain drops what
/// no rule matches.
fn lets_in(rules: &[Vec<Expr>], peers: &[Ipv4Addr], packet: Packet) -> bool {
    for rule in rules {
        let mut register: Vec<u8> = Vec::new();
        for step in rule {
            let goes_on = match step {
                Expr::Meta(META_IIF) => {
                    register = 2u32.to_ne_bytes().to_vec();
                    true
                }
                Expr::Meta(META_NFPROTO) => {
                    register = vec![NFPROTO_IPV4];
                    true
                }
                Expr::Meta(META_L4PROTO) => {
                    register = vec![packet.protocol];
                    true
                }
                Expr::Meta(key) => panic!("a rule asks for the meta key {key}"),
                // the state "new": neither established, related nor invalid
                Expr::Ct(_) => {
                    register = 8u32.to_ne_bytes().to_vec();
                    true
                }
                Expr::Payload { base, offset, len } => {
                    register = bytes_of(&packet, *base, *offset);
                    assert_eq!(register.len(), *len as usize);
                    true
                }
                Expr::Bitwise { mask, xor } => {
                    register = register
                        .iter()
                        .zip(mask)
                        .zip(xor)
                        .map(|((r, m), x)| (r & m) ^ x)
                        .collect();
                    true
                }
                Expr::Cmp(op, value) => (register == *value) == (*op == CMP_EQ),
                Expr::Lookup(_) => peers.iter().any(|p| p.octets().as_slice() == register),
                Expr::Verdict(code) => return *code == NF_ACCEPT,
            };
            if !goes_on {
                break;
            }
        }
    }
    false
}

fn with_door(port: u16) -> NodeToml {
    NodeToml {
        native: Some(NativeToml {
            address: ListenAddress::Every,
            port,
            anchors: AnchorsToml::default(),
        }),
        ..node(on())
    }
}

/// A packet of a stranger to the UDP port `to_port`.
fn udp(to_port: u16) -> Packet {
    Packet {
        protocol: IPPROTO_UDP,
        from: [8, 8, 4, 4],
        to_port,
    }
}

#[test]
fn the_port_of_the_new_door_is_open_only_when_native_is_set() {
    // both builds, and both tables: the minimal one is what a node has when the kernel refused the
    // full one, and a device has to reach it then too
    for release in [false, true] {
        let shut = plan_for(&node(on()), release);
        let open = plan_for(&with_door(NATIVE_PORT), release);
        for table in [rules, rules_minimal] {
            assert!(!lets_in(&table(&shut), &shut.peers, udp(NATIVE_PORT)));
            assert!(lets_in(&table(&open), &open.peers, udp(NATIVE_PORT)));
        }
        assert_eq!((shut.door, open.door), (None, Some(NATIVE_PORT)));
        assert!(open.udp_any.contains(&NATIVE_PORT), "the status names it");
    }
}

#[test]
fn the_door_opens_its_udp_port_and_no_other() {
    let shut = plan_for(&node(on()), true);
    let open = plan_for(&with_door(NATIVE_PORT), true);
    for table in [rules, rules_minimal] {
        let (before, after) = (table(&shut), table(&open));
        for port in 1..=u16::MAX {
            for protocol in [IPPROTO_TCP, IPPROTO_UDP] {
                let packet = Packet {
                    protocol,
                    ..udp(port)
                };
                let door = protocol == IPPROTO_UDP && port == NATIVE_PORT;
                assert_eq!(
                    lets_in(&after, &open.peers, packet),
                    lets_in(&before, &shut.peers, packet) || door,
                    "protocol {protocol}, port {port}"
                );
            }
        }
    }
}

#[test]
fn a_door_whose_port_the_system_picks_is_named_in_the_status() {
    let plan = plan_for(&with_door(0), true);
    assert_eq!(plan.door, None);
    assert!(!plan.udp_any.contains(&0));
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.contains("[native] port = 0")),
        "{:?}",
        plan.warnings
    );
}

#[test]
fn a_door_on_the_port_of_iroh_gets_one_rule() {
    let mut node = with_door(NATIVE_PORT);
    node.iroh.port = Some(NATIVE_PORT);
    let plan = plan_for(&node, true);
    assert_eq!(plan.udp_any, vec![NATIVE_PORT]);
    assert_eq!(plan.door, Some(NATIVE_PORT));
    // the minimal table leaves iroh out, and the door stays open there
    assert!(lets_in(
        &rules_minimal(&plan),
        &plan.peers,
        udp(NATIVE_PORT)
    ));
}
