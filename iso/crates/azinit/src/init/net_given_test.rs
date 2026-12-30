//! The network cards of the first settings, as init configures them.

use azlin_proto::node_json::{read, Given};

use super::*;

fn node(net: &str) -> NodeJson {
    let text = format!(
        r#"{{"v":1,"join_code":"{}a","net":{net}}}"#,
        azlin_proto::node_json::JoinCode::BEGINS
    );
    match read(text.as_bytes()) {
        Ok(Given::Here(node)) => node,
        other => panic!("{other:?}"),
    }
}

fn card(number: &str, name: &str) -> (Mac, String) {
    (Mac::try_from(number.to_string()).unwrap(), name.to_string())
}

/// The settings were made in a rescue system, where the cards had other names and another order.
#[test]
fn a_card_is_found_by_its_number_and_not_by_its_place() {
    let node = node(
        r#"[
            {"card":"96:00:03:a1:b2:c3","dhcp":true,"fixed":[{"addr":"2001:db8:7::1/64","gw":"fe80::1"}]},
            {"card":"86:00:00:0d:11:22","fixed":[{"addr":"10.0.0.3/16"},{"addr":"203.0.113.7/32","gw":"172.31.1.1"}]}
        ]"#,
    );
    let here = [
        card("86:00:00:0D:11:22", "eth0"),
        card("96:00:03:a1:b2:c3", "eth1"),
    ];
    let nets = nets_given(&node, &here);
    let names: Vec<&str> = nets.iter().map(|net| net.iface.as_str()).collect();
    assert_eq!(names, ["eth1", "eth0"]);

    assert!(nets[0].dhcp);
    assert_eq!(nets[0].addr, ["2001:db8:7::1/64"]);
    assert_eq!(nets[0].gateway4, None);
    assert_eq!(nets[0].gateway6.as_deref(), Some("fe80::1"));

    assert!(!nets[1].dhcp);
    assert_eq!(nets[1].addr, ["10.0.0.3/16", "203.0.113.7/32"]);
    assert_eq!(nets[1].gateway4.as_deref(), Some("172.31.1.1"));
    assert_eq!(nets[1].gateway6, None);
}

/// It would answer for the address in a network that does not know it.
#[test]
fn the_address_of_a_missing_card_goes_to_no_other_card() {
    let node = node(
        r#"[
            {"card":"96:00:03:a1:b2:c3","fixed":[{"addr":"203.0.113.7/24","gw":"203.0.113.1"}]},
            {"card":"86:00:00:0d:11:22","dhcp":true}
        ]"#,
    );
    let here = [
        card("86:00:00:0d:11:22", "eth0"),
        card("86:00:00:0d:11:23", "eth1"),
    ];
    let nets = nets_given(&node, &here);
    assert_eq!(nets.len(), 1);
    assert_eq!(nets[0].iface, "eth0");
    assert!(nets[0].dhcp && nets[0].addr.is_empty() && nets[0].gateway4.is_none());
}
