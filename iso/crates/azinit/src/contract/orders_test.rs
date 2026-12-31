use azlin_orders::Role;
use azlin_proto::placement::fixture;
use azlin_proto::placement::sign::{key_trust, MapTrust, KEY_OVERLAP_SECS};

use super::*;

const NODE_TOML: &str = "node_id = 7\nseed = \"base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\ncontrol_token = \"old\"\n";

fn server(byte: u8) -> Id {
    Id::parse(&format!("{byte:02x}").repeat(48)).unwrap()
}

/// AzCtl and the server work the number out on their own, also when they are of two releases. The two numbers here were made with another program.
#[test]
fn a_desk_has_the_number_that_everybody_works_out() {
    let salt = DeskSalt::from_bytes([0x19; 32]);
    let number = |desk| desk_number(&server(0x11), desk, &salt).to_string();
    assert_eq!(
        number(OrderDesk::Store),
        "132bb6e802a09c08e985adf0554873b4459968a0582852d97521759e58e26d9a"
    );
    assert_eq!(
        number(OrderDesk::Machine),
        "48b29aed08e0395af3a2eb7815130cc98a5c37f115e2f063b4d0781d99d62762"
    );
}

/// A server that somebody took over says the salt of another one, and hopes to get an order that works there.
#[test]
fn a_salt_that_was_copied_makes_another_number() {
    let salt = DeskSalt::from_bytes([7; 32]);
    let mine = desk_number(&server(1), OrderDesk::Machine, &salt);
    assert_ne!(mine, desk_number(&server(2), OrderDesk::Machine, &salt));
}

#[test]
fn only_the_map_keys_that_still_sign_give_orders() {
    let rows = [
        fixture::vouched(&fixture::map_key(1), 0),
        fixture::vouched(&fixture::map_key(2), 1_000),
        fixture::vouched_for(&fixture::map_key(3), "map,seeds", 2_000),
    ];
    let trust = key_trust(Some(&fixture::issuer()), &[], &rows);
    let who = |now: i64| {
        let keys = signers(&trust, now).unwrap();
        let of = keys.entries().iter();
        of.map(|entry| (entry.role, entry.name.as_str().to_string()))
            .collect::<Vec<_>>()
    };
    let root = (Role::Owner, "the root key of the cluster".to_string());
    let gen = |number: u32| (Role::Admin, format!("map key {number}"));
    assert_eq!(who(1_000), [root.clone(), gen(1), gen(2)]);
    // the first one has ended, and the third was never allowed to
    assert_eq!(who(1_000 + KEY_OVERLAP_SECS), [root, gen(2)]);
}

#[test]
fn a_server_without_a_map_key_takes_orders_from_nobody() {
    assert_eq!(signers(&MapTrust::default(), 1), Err(NoSigners::NoMap));
}

/// The number of the suite stands in this file, and here a real key says that it is the right one.
#[test]
fn a_map_key_reads_as_a_key_for_orders() {
    let key = fixture::map_key(1);
    let rows = [fixture::vouched(&key, 0)];
    let trust = key_trust(Some(&fixture::issuer()), &[], &rows);
    let keys = signers(&trust, 1).unwrap();
    let signs = PublicKey::of(&key.order_keys().verify_keys());
    assert_eq!(
        keys.entry(&signs).map(|entry| entry.role),
        Some(Role::Admin)
    );
}

#[test]
fn a_change_of_the_network_goes_back_to_what_was_there() {
    let net = Vswitch {
        vlan_id: 4000,
        address: "10.42.0.11/24".to_string(),
        mtu: 1400,
        iface: None,
    };
    let changes = [
        NetChange::Firewall(Filter::Off),
        NetChange::Vswitch(PrivateNet::Is(net)),
    ];
    let read = |text: &str| NodeToml::parse(text).unwrap();
    for change in changes {
        let before = NetSettings::of(&read(NODE_TOML));
        let changed = change.apply(NODE_TOML).unwrap();
        assert_ne!(NetSettings::of(&read(&changed)), before, "{change:?}");
        let again = read(&change.back(&before).apply(&changed).unwrap());
        assert_eq!(NetSettings::of(&again), before);
        // the rest of the file stays as it was
        assert_eq!(again.node_id, 7);
        assert_eq!(
            again.control_token.expose(),
            read(NODE_TOML).control_token.expose()
        );
    }
}

/// Only the card changes. Number, address and MTU were right before too, so they alone would say "it is there" before init has done anything.
#[test]
fn a_move_to_another_card_is_not_seen_in_the_network_from_before() {
    let on = |card: Option<&str>| Vswitch {
        vlan_id: 4000,
        address: "10.42.0.11/24".to_string(),
        mtu: 1400,
        iface: card.map(String::from),
    };
    let mut net = NetStatus::default();
    net.vswitch.state = VlanState::Up;
    net.vswitch.vlan_id = Some(4000);
    net.vswitch.address = Some("10.42.0.11/24".to_string());
    net.vswitch.mtu = Some(1400);
    net.vswitch.made_from = Some(on(Some("eth1")));
    let to = |card| NetChange::Vswitch(PrivateNet::Is(on(card)));
    assert!(to(Some("eth1")).is_seen_in(&net));
    assert!(!to(None).is_seen_in(&net));
    net.vswitch.state = VlanState::Failed;
    assert!(!to(Some("eth1")).is_seen_in(&net));
}

#[test]
fn a_private_network_that_no_server_can_have_is_not_written() {
    let net = Vswitch {
        vlan_id: 4095,
        address: "10.42.0.11/24".to_string(),
        mtu: 1400,
        iface: None,
    };
    let change = NetChange::Vswitch(PrivateNet::Is(net));
    assert!(change.apply(NODE_TOML).is_err());
}

/// The account of an order is typed by a person or copied from a list. A half of its number is no account.
#[test]
fn an_order_names_the_whole_account() {
    let whole = r#"{"show-account":{"account":"000102030405060708090a0b0c0d0e0f"}}"#;
    let order: StoreOrder = serde_json::from_str(whole).unwrap();
    assert_eq!(serde_json::to_string(&order).unwrap(), whole);
    let half = r#"{"show-account":{"account":"0001020304050607"}}"#;
    assert!(serde_json::from_str::<StoreOrder>(half).is_err());
}
