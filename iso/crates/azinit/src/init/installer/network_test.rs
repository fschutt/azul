//! The answers of init, read by the program that asks for them.

use std::collections::BTreeMap;

use azlin_node_setup::{
    server::bed::{image, pack},
    Card, GivenBy, Seen,
};
use azlin_proto::node_json::{Mac, NodeJson};

use super::*;
use crate::init::{
    installer::orders::tests::server,
    net_cards::{matched, nets_of, Here},
};

fn with_cards(net: &str) -> NodeJson {
    let text = format!(
        r#"{{"v":1,"join_code":"{}","net":{net}}}"#,
        azlin_proto::iso_start::a_node('a').join_code.expose()
    );
    match azlin_proto::node_json::read(text.as_bytes()).unwrap() {
        azlin_proto::node_json::Given::Here(node) => node,
        azlin_proto::node_json::Given::NotYet => panic!("no settings"),
    }
}

/// The card of the test server has a fixed IPv4 address, and the network gave it another one and one for IPv6. Two more lines of the kernel are no
/// addresses that anybody can use for long.
#[test]
fn the_set_up_sees_the_addresses_that_init_gave_to_the_cards() {
    let node = with_cards(
        r#"[{"card":"96:00:03:a1:b2:c3","dhcp":true,"fixed":[{"addr":"203.0.113.7/26","gw":"203.0.113.1"},{"addr":"2001:db8::7/64","gw":"fe80::1"}]},
            {"card":"96:00:03:00:00:01","fixed":[{"addr":"10.0.0.7/8"}]}]"#,
    );
    let here = [Here {
        name: "eth0".to_string(),
        mac: Some(Mac::try_from("96:00:03:a1:b2:c3".to_string()).unwrap()),
    }];
    let nets = matched(&nets_of(&node), &here).nets;
    let lease = Lease {
        addr: Ipv4Addr::new(198, 51, 100, 9),
        mask: Ipv4Addr::new(255, 255, 255, 0),
        router: Some(Ipv4Addr::new(198, 51, 100, 1)),
        dns: vec![],
        server: None,
        lease: azlin_proto::units::Secs::new(3600),
    };
    let six = "\
20010db8000000000000000000000007 02 40 00 80     eth0
20010db80007000000000000000000aa 02 40 00 00     eth0
20010db80007000000000000000000bb 02 40 00 01     eth0
fe800000000000009400000300a1b2c3 02 40 20 80     eth0
00000000000000000000000000000001 01 80 10 80       lo
";
    let answers = Answers::of(&nets, &[("eth0".to_string(), lease)], six);
    let (bed, folder) = server("iso-addresses");
    answers.write(&folder).unwrap();

    let seen = bed.look(bed.signed(&pack(&image())));
    let Seen::Known(cards) = seen.cards else {
        panic!("{:?}", seen.problems)
    };
    let [Card {
        addresses: Seen::Known(addresses),
        routers: Seen::Known(routers),
        ..
    }] = &cards[..]
    else {
        panic!("{cards:?}")
    };
    let addresses: BTreeMap<String, GivenBy> = addresses
        .iter()
        .map(|held| {
            let (ip, network) = (held.address.ip(), held.address.network());
            (format!("{ip}/{network}"), held.by)
        })
        .collect();
    let wanted = [
        ("203.0.113.7/26", GivenBy::File),
        ("198.51.100.9/24", GivenBy::Network),
        ("2001:db8::7/64", GivenBy::File),
        ("2001:db8:7::aa/64", GivenBy::Network),
    ];
    assert_eq!(
        addresses,
        wanted.map(|(address, by)| (address.to_string(), by)).into()
    );
    let mut routers: Vec<String> = routers.iter().map(ToString::to_string).collect();
    routers.sort();
    assert_eq!(routers, ["198.51.100.1", "203.0.113.1", "fe80::1"]);
}
