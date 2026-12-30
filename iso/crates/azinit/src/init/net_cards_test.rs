use azlin_proto::node_json::{read, Given};

use super::*;

const FIRST: &str = "96:00:03:a1:b2:c3";
const SECOND: &str = "86:00:00:0d:11:22";

fn mac(text: &str) -> Mac {
    Mac::try_from(text.to_string()).unwrap()
}

fn card(name: &str, number: &str) -> Here {
    Here {
        name: name.into(),
        mac: Some(mac(number)),
    }
}

/// A public card with a router, and one for the network between the servers.
fn settings() -> Vec<Net> {
    let file = format!(
        r#"{{ "v": 1, "join_code": "azlin-join-v1:abc", "net": [
            {{ "card": "{SECOND}", "fixed": [{{ "addr": "10.0.0.3/16" }}] }},
            {{ "card": "{FIRST}", "dhcp": true, "fixed": [{{ "addr": "2001:db8:7::1/64", "gw": "fe80::1" }}] }}
        ] }}"#
    );
    let Ok(Given::Here(node)) = read(file.as_bytes()) else {
        panic!("this is a node.json");
    };
    nets_of(&node)
}

fn names(nets: &[Net]) -> Vec<(&str, usize)> {
    nets.iter()
        .map(|net| (net.iface.as_str(), net.addr.len()))
        .collect()
}

#[test]
fn a_node_json_says_the_same_as_a_node_toml() {
    let nets = settings();
    assert_eq!(names(&nets), [(SECOND, 1), (FIRST, 1)]);
    let public = &nets[1];
    assert_eq!(public.addr, ["2001:db8:7::1/64"]);
    assert_eq!(
        (public.dhcp, &public.gateway4, public.gateway6.as_deref()),
        (true, &None, Some("fe80::1"))
    );
    assert!(!nets[0].dhcp && nets[0].gateway4.is_none() && nets[0].gateway6.is_none());
}

/// The rescue system said `enp1s0`, and this kernel has the cards the other way round.
#[test]
fn a_card_is_found_by_its_number() {
    let here = [card("eth0", SECOND), card("eth1", FIRST)];
    let found = matched(&settings(), &here);
    assert_eq!(names(&found.nets), [("eth0", 1), ("eth1", 1)]);
    assert!(found.nets[1].dhcp && found.notes.is_empty());
}

#[test]
fn a_card_that_is_not_here_is_passed_over_and_said() {
    let found = matched(
        &settings(),
        &[card("eth0", "96:00:03:00:00:01"), card("eth1", FIRST)],
    );
    assert_eq!(names(&found.nets), [("eth1", 1)]);
    let wanted = SECOND.to_string();
    assert_eq!(found.notes, [Note::NoCard { wanted }]);
}

/// A virtual server that was restored from a copy has a new card.
#[test]
fn the_only_card_gets_the_addresses_that_lead_out() {
    let found = matched(&settings(), &[card("eth0", "96:00:03:00:00:01")]);
    assert_eq!(names(&found.nets), [("eth0", 1)]);
    assert!(found.nets[0].dhcp, "not the network between the servers");
    let (first, second) = (FIRST.to_string(), SECOND.to_string());
    let name = "eth0".to_string();
    let notes = [
        Note::OnlyCard {
            wanted: first,
            name,
        },
        Note::NoCard { wanted: second },
    ];
    assert_eq!(found.notes, notes);
    // of two unknown cards nobody can say which one it is: both are asked for an address
    let two = [
        card("eth0", "96:00:03:00:00:01"),
        card("eth1", "96:00:03:00:00:02"),
    ];
    let found = matched(&settings(), &two);
    assert!(found.nets.is_empty() && found.notes.len() == 2);
}

#[test]
fn a_card_that_is_named_by_its_name_stays() {
    let by_name = Net {
        iface: "eth7".into(),
        dhcp: true,
        ..Net::default()
    };
    let found = matched(&[by_name], &[card("eth0", FIRST)]);
    assert_eq!(names(&found.nets), [("eth7", 0)]);
    assert!(found.notes.is_empty());
    let none = matched(&[], &[card("eth0", FIRST)]);
    assert!(none.nets.is_empty() && none.notes.is_empty());
}

/// A bridge has the number of the card behind it. The addresses go to the card.
#[test]
fn only_devices_are_cards() {
    let class = tempfile::tempdir().unwrap();
    for (name, number) in [("br0", FIRST), ("eth0", FIRST), ("eth1", "nonsense")] {
        std::fs::create_dir_all(class.path().join(name)).unwrap();
        std::fs::write(
            class.path().join(name).join("address"),
            format!("{number}\n"),
        )
        .unwrap();
    }
    for name in ["eth0", "eth1"] {
        std::fs::create_dir(class.path().join(name).join("device")).unwrap();
    }
    let names = ["br0", "eth0", "eth1"].map(str::to_string).to_vec();
    let unread = Here {
        name: "eth1".into(),
        mac: None,
    };
    assert_eq!(cards(class.path(), names), [card("eth0", FIRST), unread]);
}
