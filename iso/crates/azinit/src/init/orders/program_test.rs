//! Orders to the machine, with a network that stands in the memory of the test. The desk writes its real files.

use azlin_orders::{frame, read_answer, seal, Act, HexBytes, Number, OsRng};
use azlin_proto::admin_doc::{FirewallState, VlanState};
use azlin_proto::node_toml::{Vswitch, DEFAULT_VSWITCH_MTU};
use azlin_proto::placement::fixture;
use azlin_proto::placement::sign::{MapKey, Uses};
use azlin_wire::ids::DeskSalt;

use super::*;
use crate::contract::orders::{desk_number, PrivateNet};

/// init with a network that comes up at once, or never.
struct Server {
    folder: tempfile::TempDir,
    net: NetSettings,
    works: bool,
    wrote: Vec<NetChange>,
    boot: u32,
    kind: Kind,
}

impl Init for Server {
    fn write(&mut self, change: &NetChange) -> Wrote {
        self.net = self.net.clone().with(change);
        self.wrote.push(change.clone());
        Wrote::Yes
    }

    fn net(&mut self) -> Net {
        let mut net = NetStatus::default();
        net.firewall.state = match self.net.filter {
            Filter::On => FirewallState::On,
            Filter::Off => FirewallState::Off,
        };
        match &self.net.private {
            PrivateNet::None => {}
            PrivateNet::Is(_) if !self.works => {
                net.vswitch.state = VlanState::Failed;
                net.vswitch.error = Some("no card for it".into());
            }
            PrivateNet::Is(is) => {
                net.vswitch.state = VlanState::Up;
                net.vswitch.made_from = Some(is.clone());
                net.vswitch.vlan_id = Some(is.vlan_id);
                net.vswitch.address = Some(is.address.clone());
                net.vswitch.mtu = Some(is.mtu);
            }
        }
        Some(Box::new(net))
    }
}

type Said = Ended<MachineDone, MachineNo>;
type Yes = Ended<frame::Done, frame::No>;

fn network(number: u16) -> NetChange {
    NetChange::Vswitch(PrivateNet::Is(Vswitch {
        vlan_id: number,
        address: "10.1.0.7/24".into(),
        mtu: DEFAULT_VSWITCH_MTU,
        iface: None,
    }))
}

fn operator() -> MapKey {
    fixture::map_key(1)
}

fn his_row() -> Vec<KeyRow> {
    vec![fixture::vouched(&operator(), 0)]
}

impl Server {
    fn new() -> Server {
        Server {
            folder: tempfile::tempdir().unwrap(),
            net: NetSettings {
                filter: Filter::On,
                private: PrivateNet::None,
            },
            works: true,
            wrote: Vec::new(),
            boot: 1,
            kind: Kind::Customers,
        }
    }

    fn does(&mut self, what: What) -> End {
        let issuer = fixture::issuer();
        let task = Task {
            server: "0b".repeat(48),
            root: Some(Root {
                key: issuer.root,
                cluster: issuer.cluster,
            }),
            kind: self.kind,
            boot: Boot(self.boot.to_string()),
            net: self.net.clone(),
            what,
        };
        let folder = self.folder.path().to_path_buf();
        carry_out_within(&folder, task, self, Duration::from_millis(1))
    }

    /// Switched off and on again: every clock of the old start is worth nothing.
    fn starts_again(&mut self) -> End {
        self.boot += 1;
        self.does(What::LookAfter)
    }

    fn order(&mut self, by: &MapKey, number: u64, act: &Act<MachineOrder>) -> HexBytes {
        let ServerId(salt) = self.does(What::LookAfter).salt.unwrap();
        let server = Id::parse(&"0b".repeat(48)).unwrap();
        let salt = DeskSalt::from_bytes(salt);
        let server = desk_number(&server, OrderDesk::Machine, &salt);
        let number = Number::new(number);
        HexBytes(
            seal(by.order_keys(), server, number, act, &mut OsRng)
                .unwrap()
                .to_vec(),
        )
    }

    /// The storage passes `order` on, over a connection that began at `began`.
    fn takes(&mut self, order: HexBytes, keys: Vec<KeyRow>, began: Option<Moment>) -> End {
        self.does(What::CarryOut(PassedOn {
            connected: began,
            keys,
            order,
        }))
    }

    /// The operator's order over a connection that began at `began`.
    fn bring(&mut self, number: u64, act: &Act<MachineOrder>, began: Moment) -> End {
        let order = self.order(&operator(), number, act);
        self.takes(order, his_row(), Some(began))
    }

    fn set(&mut self, number: u64, change: NetChange) -> Said {
        let act = Act::Own(MachineOrder::SetNet(change));
        said(&self.bring(number, &act, now()))
    }

    fn yes(&mut self, number: u64, of: u64, began: Moment) -> Yes {
        let of = Number::new(of);
        said(&self.bring(number, &Act::Frame(frame::Order::Keep { of }), began))
    }
}

fn said<T: serde::de::DeserializeOwned>(end: &End) -> T {
    read_answer(end.answer.as_ref().unwrap().as_bytes()).unwrap()
}

/// This moment, and none that a step after it can have too.
fn now() -> Moment {
    std::thread::sleep(Duration::from_millis(3));
    let Read::Known(now) = kernel::now() else {
        panic!("this computer has no clock");
    };
    std::thread::sleep(Duration::from_millis(3));
    now
}

/// The connection that was there before the change says nothing about it: the firewall lets it go on, and would close every new one.
#[test]
fn a_yes_over_the_old_connection_does_not_keep_a_change() {
    let mut server = Server::new();
    let before = server.net.clone();
    let old = now();
    assert!(matches!(
        server.set(1, network(7)),
        Ended::Done(MachineDone::Set(_))
    ));

    assert_eq!(server.yes(2, 1, old), Ended::No(frame::No::OldConnection));
    let end = server.starts_again();
    assert_eq!((end.waits, &server.net), (Waits::Nothing, &before));

    // the same change with a yes over a connection that began after it
    assert!(matches!(
        server.set(3, network(7)),
        Ended::Done(MachineDone::Set(_))
    ));
    assert_eq!(server.yes(4, 3, now()), Ended::Done(frame::Done::Kept));
    let end = server.starts_again();
    assert_eq!(end.waits, Waits::Nothing);
    assert_eq!(server.net, before.with(&network(7)));
}

/// The storage says when the connection began. When it does not say it, no yes counts.
#[test]
fn a_connection_without_a_beginning_keeps_no_change() {
    let mut server = Server::new();
    assert!(matches!(server.set(1, network(7)), Ended::Done(_)));
    let yes = Act::Frame(frame::Order::Keep { of: Number::new(1) });
    let order = server.order(&operator(), 2, &yes);
    let end = server.takes(order, his_row(), None);
    assert_eq!(said::<Yes>(&end), Ended::No(frame::No::ConnectionNotKnown));
    assert_eq!(end.waits, Waits::AChange);
}

/// The first change is over and has not gone back yet when the next order comes. The second one then goes back to what was there before the first.
#[test]
fn the_next_change_begins_from_what_came_back() {
    let mut server = Server::new();
    let before = server.net.clone();
    assert!(matches!(server.set(1, network(7)), Ended::Done(_)));
    let act = Act::Own(MachineOrder::SetNet(network(8)));
    let order = server.order(&operator(), 2, &act);
    server.boot += 1;
    let end = server.takes(order, his_row(), Some(now()));
    assert!(matches!(
        said::<Said>(&end),
        Ended::Done(MachineDone::Set(_))
    ));
    assert_eq!(server.net, before.clone().with(&network(8)));
    server.starts_again();
    assert_eq!(server.net, before);
}

/// Somebody has taken the storage over. He has every order that ever came through, and makes keys and orders of his own.
#[test]
fn the_store_cannot_make_an_order_to_the_machine() {
    let mut server = Server::new();
    let act = Act::Own(MachineOrder::SetNet(network(9)));

    // a key of his own, and a root key of his own that vouches for it
    let (root, key) = (fixture::root_of(66), fixture::map_key(1));
    let his = fixture::map_key_of(&root, 1, 66);
    let order = server.order(&his, 1, &act);
    let of_his_root = fixture::vouched_by(&root, &his, 0);
    let both = vec![fixture::vouched(&key, 0), of_his_root.clone()];
    for (keys, why) in [
        (vec![], Refusal::NotClaimed),
        (vec![of_his_root], Refusal::NotClaimed),
        (both, Refusal::NotSigned),
    ] {
        let end = server.takes(order.clone(), keys, Some(now()));
        assert_eq!(said::<Said>(&end), Ended::Refused(why));
    }

    // an order of the operator with one other bit
    let mut other = server.order(&operator(), 1, &Act::Own(MachineOrder::LookAtNet));
    let last = other.0.len() - 1;
    other.0[last] ^= 1;
    let end = server.takes(other, his_row(), Some(now()));
    assert_eq!(said::<Said>(&end), Ended::Refused(Refusal::NotSigned));
    assert!(server.wrote.is_empty());
}

/// The computer of the operator was stolen, and the root key has made a new map key. The storage has brought its row once. Later somebody takes the
/// storage over, holds the row back and brings an order of the stolen key.
#[test]
fn a_key_that_has_ended_once_does_not_come_back() {
    let mut server = Server::new();
    let (old, new) = (fixture::map_key(1), fixture::map_key(2));
    let rows = [
        fixture::vouched(&old, 0),
        fixture::root().vouch(&new, Uses::ALL, 2, 0).unwrap(),
    ];
    let look = Act::Own(MachineOrder::LookAtNet);
    let order = server.order(&new, 1, &look);
    let end = server.takes(order, rows.to_vec(), Some(now()));
    assert!(matches!(
        said::<Said>(&end),
        Ended::Done(MachineDone::Net(Some(_)))
    ));

    let order = server.order(&old, 2, &look);
    let end = server.takes(order, rows[..1].to_vec(), Some(now()));
    assert_eq!(said::<Said>(&end), Ended::Refused(Refusal::NotSigned));
}

#[test]
fn a_list_of_keys_that_cannot_be_read_stops_every_order() {
    let mut server = Server::new();
    assert!(matches!(server.set(1, network(7)), Ended::Done(_)));
    std::fs::write(server.folder.path().join("map-keys.json"), "[{").unwrap();
    let refused = Ended::Refused(Refusal::State(StatePart::Keys));
    assert_eq!(server.set(2, network(8)), refused);
}

#[test]
fn a_server_with_files_of_customers_keeps_its_firewall() {
    let mut server = Server::new();
    let off = NetChange::Firewall(Filter::Off);
    assert_eq!(
        server.set(1, off.clone()),
        Ended::No(MachineNo::KeepsItsFirewall)
    );
    assert!(server.wrote.is_empty());

    server.kind = Kind::Development;
    assert!(matches!(
        server.set(2, off),
        Ended::Done(MachineDone::Set(_))
    ));
}

#[test]
fn a_network_that_does_not_come_up_goes_back_at_once() {
    let mut server = Server::new();
    let before = server.net.clone();
    server.works = false;
    let why = "no card for it".to_string();
    let stopped = Ended::Stopped {
        why: MachineNo::DoesNotWork { why },
        left: Left::AsBefore,
    };
    assert_eq!(server.set(1, network(7)), stopped);
    assert_eq!(server.net, before);
    assert_eq!(server.does(What::LookAfter).waits, Waits::Nothing);
}

#[test]
fn a_change_to_what_is_there_already_waits_for_nothing() {
    let mut server = Server::new();
    let on = NetChange::Firewall(Filter::On);
    assert_eq!(server.set(1, on), Ended::Done(MachineDone::WasSo));
    assert!(server.wrote.is_empty());
}

/// The program knows init by the words on one line. A word that is longer than any other ends the conversation.
#[test]
fn a_line_without_an_end_is_no_word() {
    let (here, there) = UnixStream::pair().unwrap();
    let writes = std::thread::spawn(move || {
        use std::io::Write as _;
        let mut there = there;
        // it stops when the other end is closed
        while there.write_all(&[b' '; 4096]).is_ok() {}
    });
    let mut line = Line::new(here, Some(Duration::from_secs(20)));
    let heard = line.hear::<Wants>().unwrap_err();
    assert_eq!(heard.kind(), io::ErrorKind::InvalidData);
    drop(line);
    writes.join().unwrap();
}
