use azinit::contract::orders::{Filter, MachineDone, MachineOrder, NetChange};
use azlin_proto::placement::fixture;

use super::bed::{Fate, Server};
use super::*;

const ON: MachineOrder = MachineOrder::SetNet(NetChange::Firewall(Filter::On));

#[tokio::test]
async fn an_order_whose_answer_gets_lost_is_given_once_and_nobody_claims_to_know() {
    let server = Server::new([Fate::AnswerLost]);
    let mut desk = server.desk(&fixture::map_key(1));
    let ended = desk.order(ON, Vec::new()).await.unwrap();
    let why = done(desk.name(), ended).unwrap_err();
    assert_eq!(out::kind_of(&why), out::UNREACHABLE);
    assert!(why.to_string().contains("nobody knows"), "{why}");
    assert_eq!(server.inside().had, ["set-firewall"]);
}

/// A second computer has the map key too, and it gave the last 41 orders.
#[tokio::test]
async fn the_next_number_is_the_one_after_the_last_order_of_anybody() {
    let server = Server::new([]);
    server.inside().last = Number::new(41);
    let mut desk = server.desk(&fixture::map_key(1));
    let ended = desk.order(ON, Vec::new()).await.unwrap();
    assert!(matches!(ended, Ended::Done(MachineDone::Set(_))));
    assert_eq!(desk.last(), Number::new(42));
}

#[tokio::test]
async fn an_order_with_a_key_that_the_server_does_not_believe_changes_nothing() {
    let server = Server::new([]);
    let mut desk = server.desk(&fixture::map_key(2));
    let ended = desk.order(ON, Vec::new()).await.unwrap();
    let why = done(desk.name(), ended).unwrap_err();
    assert_eq!(out::kind_of(&why), out::REFUSED);
    assert!(why.to_string().contains("map key"), "{why}");
    assert_eq!(server.inside().net.filter, Filter::Off);
}

#[tokio::test]
async fn a_server_that_nobody_reaches_got_no_order() {
    let server = Server::new([Fate::NoWayIn]);
    let mut desk = server.desk(&fixture::map_key(1));
    let why = desk.order(ON, Vec::new()).await.unwrap_err();
    assert_eq!(out::kind_of(&why), out::UNREACHABLE);
    assert!(why.to_string().contains("Nothing was changed"), "{why}");
    assert!(server.inside().had.is_empty());
}
