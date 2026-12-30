//! The proof with real keys, over a real connection.

use std::net::{Ipv4Addr, UdpSocket};

use azlin_mesh::me::Members;
use azlin_mesh::proof::{Claim, CLIENT_EXPORTER};
use azlin_mesh::{Id, Member, NetworkKind};
use azlin_proto::keys::Seed;
use azlin_proto::units::ByteSize;

use azlin_wire::question::Question;

use super::*;
use crate::s3d::cluster::net::id_of;
use crate::s3d::cluster::tls::hybrid_provider;
use crate::s3d::native::between::{After, Behind, Body, Link, Out};
use crate::s3d::native::door::{open, Door, Tls};
use crate::s3d::native::settings::{Limits, Settings};
use crate::s3d::native::test_client::Client;

/// Nobody asks anything here.
struct NoVerbs;

impl Behind for NoVerbs {
    type Guest = ();

    fn enter(&self, _: Link) {}

    async fn answer(&self, (): &(), _: Question, _: &mut impl Body, _: &mut impl Out) -> After {
        After::Same
    }
}

fn node(seed: &Seed) -> (Door, Id) {
    let nobody = Members::new(NetworkKind::Storage, |_: &str, _: &Id| Member::No);
    let me = Me::new(seed.mesh_keys(), Arc::new(hybrid_provider()), nobody).unwrap();
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    socket.set_nonblocking(true).unwrap();
    let settings = Settings {
        sockets: vec![socket],
        limits: Limits::for_memory(ByteSize::gib(1)),
    };
    let tls = Tls {
        provider: Arc::new(hybrid_provider()),
        exporter: CLIENT_EXPORTER,
    };
    let keys = OwnKeys::new(Arc::new(me));
    let door = open(settings, tls, keys, NoVerbs).unwrap();
    (door, id_of(seed))
}

/// The proof names the node the client wanted, and holds on this connection. Another node with a proof of
/// its own is another node; and the proof of the right one, taken from another connection, is refused:
/// so somebody in the middle, who has one connection to each side, cannot pass it on.
#[tokio::test]
async fn the_proof_is_of_this_node_on_this_connection() {
    let (door, id) = node(&Seed::generate());
    let (other_door, other_id) = node(&Seed::generate());
    let client = Client::connect(door.address()).await.unwrap();
    let again = Client::connect(door.address()).await.unwrap();
    let other = Client::connect(other_door.address()).await.unwrap();
    let judge = |proof: &[u8], wanted: &Id, on: &Client| {
        Claim::read(proof)
            .unwrap()
            .check_for_client(wanted, &on.exporter(CLIENT_EXPORTER))
    };
    let proof = client.proof().await;
    judge(&proof, &id, &client).unwrap();
    judge(&other.proof().await, &other_id, &other).unwrap();
    assert!(judge(&proof, &other_id, &client).is_err(), "another node");
    assert!(judge(&proof, &id, &again).is_err(), "another connection");
    let mut changed = proof;
    *changed.last_mut().unwrap() ^= 1;
    assert!(judge(&changed, &id, &client).is_err(), "another signature");
}
